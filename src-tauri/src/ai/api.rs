//! AI services reached over the network, with a key. What they have in common:
//! requests, streaming, errors told in the user's words, connection checks.
//! What sets each one apart is in `adapters.rs`.
//!
//! The key comes from the keyring for the request, and goes nowhere else: not to the interface, not in an address, not in an error.

use super::{adapters, adapters::{Adapter, End}, Emit, Failure, ProviderStatus, Readiness, Reason};
use crate::config::AiProvider;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    io::{BufRead, BufReader, Read},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

/// Asked by "Test", and by a check that the list of models cannot settle.
pub const TEST_PROMPT: &str = "Reply with the word OK only";

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const PING_TIMEOUT: Duration = Duration::from_secs(60);
/// A connection found good is not checked again for this long.
const GOOD_FOR: Duration = Duration::from_secs(300);
/// Longest answer read, errors included: a hostile server must not fill the memory.
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

/// A service as the settings offer it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    kind: &'static str,
    name: &'static str,
    note: String,
    needs_key: bool,
    /// the user gives the address
    custom_address: bool,
    key_page: Option<&'static str>,
}

pub fn services() -> Vec<Service> {
    adapters::ADAPTERS
        .iter()
        .map(|a| Service {
            kind: a.kind(),
            name: a.name(),
            note: a.note(),
            needs_key: a.needs_key(),
            custom_address: a.address().is_none(),
            key_page: a.key_page(),
        })
        .collect()
}

/// Address of a custom service, tidied up. In clear only to this computer: the
/// key and the emails would be readable on the way.
fn base_address(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(tr!("The address of the service is missing"));
    }
    let bad = || tr!("The address is not valid: it looks like https://example.com/v1");
    let u = url::Url::parse(typed).map_err(|_| bad())?;
    if u.host_str().is_none_or(str::is_empty) || !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        return Err(bad());
    }
    let here = match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    match u.scheme() {
        "https" => {}
        "http" if here => {}
        "http" => return Err(tr!("The address must start with https:// (http:// only for this computer)")),
        _ => return Err(bad()),
    }
    // the whole address of the requests, copied from a manual
    let s = u.as_str().trim_end_matches('/');
    Ok(s.strip_suffix("/chat/completions").unwrap_or(s).to_string())
}

/// Where the emails would go: name of the service and address. `None` for a
/// command, and for an address that cannot be used.
pub fn destination(p: &AiProvider) -> Option<(&'static str, String)> {
    let a = adapters::find(&p.kind)?;
    let base = match a.address() {
        Some(fixed) => fixed.to_string(),
        None => base_address(&p.endpoint).ok()?,
    };
    Some((a.name(), base))
}

/// What is wrong with a key just typed, before it is stored.
pub fn check_key(kind: &str, key: &str) -> Result<(), String> {
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(tr!("The key contains spaces or characters that no key has: copy it again"));
    }
    if kind == "anthropic" && key.starts_with("sk-ant-oat") {
        return Err(tr!("This is a Claude Code token, not an API key: it works only with the Claude Code program. Add “Claude Code” as provider, or create an API key."));
    }
    Ok(())
}

/// Everything a request needs, checked without the network.
struct Target {
    id: String,
    /// as the user calls it
    name: String,
    adapter: &'static dyn Adapter,
    base: String,
    key: String,
    model: String,
}

fn target(p: &AiProvider, key: Option<String>) -> Result<Target, String> {
    let adapter = adapters::find(&p.kind).ok_or_else(|| tr!("This version of Yatagarasu does not know this kind of provider"))?;
    let base = match adapter.address() {
        Some(fixed) => fixed.to_string(),
        None => base_address(&p.endpoint)?,
    };
    let key = key.unwrap_or_default();
    if key.is_empty() && adapter.needs_key() {
        return Err(tr!("The API key is missing"));
    }
    let name = if p.name.trim().is_empty() { adapter.name() } else { p.name.trim() };
    Ok(Target { id: p.id.clone(), name: name.into(), adapter, base, key, model: p.model.trim().into() })
}

fn ready(p: &AiProvider, key: Option<String>) -> Result<Target, String> {
    let t = target(p, key)?;
    if t.model.is_empty() {
        return Err(tr!("No model chosen"));
    }
    Ok(t)
}

// ---------- network ----------

fn agent() -> &'static ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
            .http_status_as_error(false)
            // a redirect would take the key and the email somewhere not approved
            .max_redirects(0)
            .timeout_connect(Some(CHECK_TIMEOUT))
            .user_agent("Yatagarasu")
            .build()
            .into()
    })
}

impl Target {
    /// Sends a request: the body to read, or why there is none.
    fn call(&self, path: &str, body: Option<&Value>, timeout: Duration) -> Result<impl Read + use<>, Failure> {
        let url = format!("{}{path}", self.base);
        let headers = self.adapter.headers(&self.key);
        let sent = match body {
            Some(json) => {
                let mut r = agent().post(&url).header("Content-Type", "application/json");
                for (k, v) in &headers {
                    r = r.header(*k, v);
                }
                r.config().timeout_global(Some(timeout)).build().send(json.to_string())
            }
            None => {
                let mut r = agent().get(&url);
                for (k, v) in &headers {
                    r = r.header(*k, v);
                }
                r.config().timeout_global(Some(timeout)).build().call()
            }
        };
        let resp = sent.map_err(|e| self.no_answer(&e))?;
        let status = resp.status().as_u16();
        let mut read = resp.into_body().into_reader().take(MAX_ANSWER);
        if (200..300).contains(&status) {
            return Ok(read);
        }
        let mut text = Vec::new();
        let _ = (&mut read).take(64 * 1024).read_to_end(&mut text);
        Err(self.explain(status, &serde_json::from_slice(&text).unwrap_or(Value::Null)))
    }

    fn fail(&self, reason: Reason, message: String) -> Failure {
        Failure { reason, message, detail: None }
    }

    fn host(&self) -> String {
        url::Url::parse(&self.base).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
    }

    fn no_answer(&self, e: &ureq::Error) -> Failure {
        let message = match e {
            ureq::Error::Timeout(_) => tr!("{0} did not answer in time", self.name),
            ureq::Error::BadUri(_) | ureq::Error::Http(_) => return self.fail(Reason::Endpoint, self.wrong_address()),
            _ => tr!("Cannot reach {0}: check the connection, and that the service is running", self.host()),
        };
        self.fail(Reason::Unreachable, message)
    }

    fn wrong_address(&self) -> String {
        tr!("{0} does not answer like an AI service: check the address in the settings", self.host())
    }

    /// Turns an error of the service into one of ours. Services agree on the
    /// status codes only in part: the names of the errors come first.
    fn explain(&self, status: u16, body: &Value) -> Failure {
        // Gemini sometimes puts the error in a list
        let body = body.get(0).unwrap_or(body);
        let e = &body["error"];
        let said = e["message"].as_str().or(e.as_str()).or(body["message"].as_str()).unwrap_or("");
        let mut names: Vec<&str> = ["/type", "/code", "/status", "/details/error_code"].iter().filter_map(|p| e.pointer(p)?.as_str()).collect();
        names.extend(e["details"].as_array().into_iter().flatten().filter_map(|d| d["reason"].as_str()));
        let names = names.join(" ").to_lowercase();
        let named = |any: &[&str]| any.iter().any(|n| names.contains(n));

        let reason = if named(&["model_not_found"]) || (status == 404 && said.to_lowercase().contains("model")) {
            Reason::Model
        } else if matches!(status, 401 | 403) || named(&["api_key_invalid", "invalid_api_key", "authentication", "unauthenticated", "permission"]) {
            Reason::Auth
        } else if matches!(status, 402 | 429) || named(&["rate_limit", "quota", "resource_exhausted", "billing", "spend_limit"]) {
            Reason::Limit
        } else if matches!(status, 300..400 | 404 | 405) {
            Reason::Endpoint
        } else if status == 408 || status >= 500 || named(&["overloaded", "api_error", "server_error", "unavailable", "timeout", "internal"]) {
            Reason::Unreachable
        } else {
            Reason::Rejected
        };
        let message = match reason {
            Reason::Model => tr!("The model “{0}” is not available on {1}: choose another one in the settings", self.model, self.name),
            Reason::Auth if self.key.is_empty() => tr!("{0} asks for an API key: add it in the settings", self.name),
            Reason::Auth => tr!("{0} did not accept the API key: check it in the settings, or create a new one", self.name),
            Reason::Limit => tr!("{0} accepts no more requests for now: a limit was reached, or the credit is used up", self.name),
            Reason::Endpoint => self.wrong_address(),
            Reason::Unreachable => tr!("{0} is not working right now: try again in a few minutes", self.name),
            _ => tr!("{0} refused the request", self.name),
        };
        // for a refused key the service quotes a part of it: not repeated
        let detail = (reason != Reason::Auth && !said.is_empty()).then(|| self.without_key(said));
        Failure { reason, message, detail }
    }

    fn without_key(&self, said: &str) -> String {
        let said = if self.key.is_empty() { said.to_string() } else { said.replace(&self.key, "•••") };
        said.chars().take(400).collect()
    }

    fn models(&self) -> Result<Vec<String>, Failure> {
        let mut text = Vec::new();
        self.call(self.adapter.models_path(), None, CHECK_TIMEOUT)?
            .read_to_end(&mut text)
            .map_err(|_| self.fail(Reason::Unreachable, tr!("The connection to {0} was interrupted", self.name)))?;
        let v: Value = serde_json::from_slice(&text).map_err(|_| self.fail(Reason::Endpoint, self.wrong_address()))?;
        Ok(self.adapter.models(&v).into_iter().filter(|m| !m.is_empty()).collect())
    }

    /// Sends the prompt and gives out the text as it comes; stops when `give`
    /// returns `false`. A service that does not stream answers in one piece.
    fn generate(&self, prompt: &str, timeout: Duration, give: &mut dyn FnMut(String) -> bool) -> Result<(), Failure> {
        let (path, body) = self.adapter.request(&self.model, prompt);
        let mut lines = BufReader::new(self.call(&path, Some(&body), timeout)?);
        let interrupted = || self.fail(Reason::Unreachable, tr!("The connection to {0} was interrupted", self.name));
        let (mut line, mut rest) = (Vec::new(), Vec::new());
        let (mut wrote, mut end, mut events) = (false, None, false);
        let mut take = |v: &Value, wrote: &mut bool, end: &mut Option<End>| -> Result<bool, Failure> {
            if !v["error"].is_null() {
                return Err(self.explain(200, v));
            }
            let piece = self.adapter.read(v);
            *end = piece.end.or(*end);
            *wrote |= !piece.text.trim().is_empty();
            Ok(piece.text.is_empty() || give(piece.text))
        };
        loop {
            line.clear();
            if lines.read_until(b'\n', &mut line).map_err(|_| interrupted())? == 0 {
                break;
            }
            let Some(data) = line.strip_prefix(b"data:") else {
                if !events {
                    rest.extend_from_slice(&line);
                }
                continue;
            };
            events = true;
            let data = data.trim_ascii();
            if data == b"[DONE]" {
                end = end.or(Some(End::Complete));
                break;
            }
            if let Ok(v) = serde_json::from_slice(data)
                && !take(&v, &mut wrote, &mut end)?
            {
                return Ok(());
            }
        }
        if !events {
            let v: Value = serde_json::from_slice(&rest).map_err(|_| self.fail(Reason::Endpoint, self.wrong_address()))?;
            if !take(&v, &mut wrote, &mut end)? {
                return Ok(());
            }
        }
        match end {
            // closed half way: without this a cut text would pass for the whole answer
            None if events => Err(interrupted()),
            None if !wrote => Err(self.fail(Reason::Endpoint, self.wrong_address())),
            Some(End::Cut) => Err(self.fail(Reason::Rejected, tr!("The answer was cut: it is longer than the model can write"))),
            Some(End::Refused) => Err(self.fail(Reason::Rejected, tr!("{0} declined to answer this request", self.name))),
            _ if !wrote => Err(self.fail(Reason::Rejected, tr!("{0} gave an empty answer", self.name))),
            _ => Ok(()),
        }
    }
}

// ---------- what is known of each connection ----------

struct Outcome {
    /// address, model and key it is about
    of: u64,
    at: Instant,
    result: Result<(), Failure>,
    /// from a real request, not from the list of models
    real: bool,
}

fn outcomes() -> &'static Mutex<HashMap<String, Outcome>> {
    static O: OnceLock<Mutex<HashMap<String, Outcome>>> = OnceLock::new();
    O.get_or_init(Default::default)
}

impl Target {
    fn mark(&self) -> u64 {
        static S: OnceLock<RandomState> = OnceLock::new();
        S.get_or_init(RandomState::new).hash_one((self.adapter.kind(), &self.base, &self.model, &self.key))
    }

    /// Notes how it went, and returns what to believe: some services show the
    /// list of models to anyone, so it does not clear a request that failed.
    fn note(&self, result: Result<(), Failure>, real: bool) -> Result<(), Failure> {
        let mut all = outcomes().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(o) = all.get(&self.id)
            && o.of == self.mark() && o.real && !real && result.is_ok() && o.result.is_err()
        {
            return o.result.clone();
        }
        all.insert(self.id.clone(), Outcome { of: self.mark(), at: Instant::now(), result: result.clone(), real });
        result
    }

    /// Checks address, key and model. The list of models costs nothing; a real
    /// request is made only if it cannot tell, or if the last one failed.
    fn check(&self) -> Result<(), Failure> {
        let failed = outcomes().lock().unwrap_or_else(|p| p.into_inner()).get(&self.id).is_some_and(|o| o.of == self.mark() && o.real && o.result.is_err());
        if !failed {
            match self.models() {
                Ok(list) if list.iter().any(|m| *m == self.model || m.strip_suffix(":latest") == Some(&self.model)) => return self.note(Ok(()), false),
                // not every compatible service has a list
                Ok(_) => {}
                Err(e) if matches!(e.reason, Reason::Endpoint | Reason::Rejected) => {}
                Err(e) => return self.note(Err(e), false),
            }
        }
        self.note(self.generate(TEST_PROMPT, PING_TIMEOUT, &mut |_| true), true)
    }
}

fn told(id: &str, result: Result<(), Failure>) -> ProviderStatus {
    match result {
        Ok(()) => ProviderStatus { id: id.into(), state: Readiness::Available, reason: None, problem: None },
        Err(e) => ProviderStatus {
            id: id.into(),
            state: Readiness::Unavailable,
            reason: Some(e.reason),
            problem: Some(match e.detail {
                Some(d) if e.reason == Reason::Rejected => format!("{}: {d}", e.message),
                _ => e.message,
            }),
        },
    }
}

fn incomplete(id: &str, problem: String) -> ProviderStatus {
    ProviderStatus { id: id.into(), state: Readiness::Incomplete, reason: None, problem: Some(problem) }
}

/// What is known without the network: `Checking` means to call `check`.
pub fn status(p: &AiProvider, key: Option<String>) -> ProviderStatus {
    let t = match ready(p, key) {
        Ok(t) => t,
        Err(problem) => return incomplete(&p.id, problem),
    };
    let good = outcomes()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&p.id)
        .is_some_and(|o| o.of == t.mark() && o.result.is_ok() && o.at.elapsed() < GOOD_FOR);
    ProviderStatus { id: p.id.clone(), state: if good { Readiness::Available } else { Readiness::Checking }, reason: None, problem: None }
}

/// Asks the service. Blocking.
pub fn check(p: &AiProvider, key: Option<String>) -> ProviderStatus {
    match ready(p, key) {
        Ok(t) => told(&p.id, t.check()),
        Err(problem) => incomplete(&p.id, problem),
    }
}

/// Models to choose from. Blocking.
pub fn models(p: &AiProvider, key: Option<String>) -> Result<Vec<String>, String> {
    target(p, key)?.models().map_err(|e| e.message)
}

/// `key` is called on a thread that may wait for the keyring.
pub async fn run(emit: Emit, p: &AiProvider, key: fn(&str) -> Option<String>, prompt: &str, cancel: oneshot::Receiver<()>, timeout: Duration) -> Result<(), Failure> {
    let (p, prompt) = (p.clone(), prompt.to_string());
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let work = tokio::task::spawn_blocking(move || {
        let t = ready(&p, key(&p.id))?;
        // when the request is cancelled nobody listens any more: the reading ends
        let result = t.generate(&prompt, timeout, &mut |text| tx.send(text).is_ok());
        match &result {
            Ok(()) if !tx.is_closed() => drop(t.note(Ok(()), true)),
            Err(e) if matches!(e.reason, Reason::Auth | Reason::Endpoint | Reason::Model | Reason::Unreachable) => drop(t.note(Err(e.clone()), true)),
            _ => {}
        }
        result
    });
    let read = async {
        // one event every 30 ms at most, as for the commands
        while let Some(mut text) = rx.recv().await {
            while let Ok(more) = rx.try_recv() {
                text.push_str(&more);
            }
            emit(text, false);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        work.await.map_err(|e| Failure::from(e.to_string()))?
    };
    tokio::select! {
        r = read => r,
        _ = cancel => Err(tr!("Cancelled").into()),
    }
}

#[cfg(test)]
#[path = "api_test.rs"]
mod tests;
