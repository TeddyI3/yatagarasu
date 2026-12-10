//! OAuth2 for IMAP/SMTP (XOAUTH2): Gmail, Microsoft 365/Outlook or any provider.
//!
//! "Authorization code" flow with PKCE (S256) and a loopback redirect
//! (`http://127.0.0.1:<random port>/`), as recommended for native apps
//! (RFC 8252). The refresh token goes to the keyring; the access token stays
//! in memory only and is renewed when it expires.

use crate::config::{self, Account, OAuthSettings};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use url::Url;

const FLOW_TIMEOUT: Duration = Duration::from_secs(300);

/// Known endpoints and scopes.
pub fn preset(provider: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match provider {
        "google" => Some((
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://oauth2.googleapis.com/token",
            // mail and calendar (CalDAV) with a single consent
            "https://mail.google.com/ https://www.googleapis.com/auth/calendar",
        )),
        "microsoft" => Some((
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send offline_access",
        )),
        _ => None,
    }
}

/// Credentials of the app registered with Google/Microsoft, the same for every
/// account: with these, signing in is one click, as in other clients.
/// Sources, in order: `oauth-clients.json` in the configuration folder
/// (imported from the settings), then the build-time variables
/// `YATA_GOOGLE_CLIENT_ID`/`YATA_GOOGLE_CLIENT_SECRET`/`YATA_MICROSOFT_CLIENT_ID`.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppClient {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct AppClients {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    google: Option<AppClient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    microsoft: Option<AppClient>,
}

const CLIENTS_FILE: &str = "oauth-clients.json";

/// App credentials read once and kept in memory (they change only through
/// `save_clients`).
fn clients_memory() -> &'static Mutex<Option<AppClients>> {
    static M: OnceLock<Mutex<Option<AppClients>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

fn load_clients() -> AppClients {
    let mut m = clients_memory().lock().unwrap_or_else(|p| p.into_inner());
    #[cfg(not(test))]
    if let Some(c) = m.as_ref() {
        return c.clone();
    }
    let c: AppClients = config::config_dir()
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join(CLIENTS_FILE)).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    *m = Some(c.clone());
    c
}

fn save_clients(c: &AppClients) -> Result<(), String> {
    config::write_private_file(CLIENTS_FILE, serde_json::to_string_pretty(c).map_err(|e| e.to_string())?.as_bytes())?;
    *clients_memory().lock().unwrap_or_else(|p| p.into_inner()) = Some(c.clone());
    Ok(())
}

/// Drops the in-memory copy of `oauth-clients.json` so the next call re-reads
/// it from disk (used by the background daemon on Reload).
pub fn reload_clients() {
    *clients_memory().lock().unwrap_or_else(|p| p.into_inner()) = None;
}

pub fn app_client(provider: &str) -> Option<AppClient> {
    let file = load_clients();
    let (stored, id, secret) = match provider {
        "google" => (file.google, option_env!("YATA_GOOGLE_CLIENT_ID"), option_env!("YATA_GOOGLE_CLIENT_SECRET")),
        "microsoft" => (file.microsoft, option_env!("YATA_MICROSOFT_CLIENT_ID"), None),
        _ => return None,
    };
    stored.filter(|c| !c.client_id.trim().is_empty()).or_else(|| {
        id.filter(|i| !i.is_empty())
            .map(|i| AppClient { client_id: i.into(), client_secret: secret.map(str::to_string) })
    })
}

/// Imports the JSON file downloaded from Google Cloud ("Desktop app" client).
pub fn import_google_client(json: &str) -> Result<(), String> {
    let client = parse_google_client(json)?;
    let mut c = load_clients();
    c.google = Some(client);
    save_clients(&c)
}

fn parse_google_client(json: &str) -> Result<AppClient, String> {
    #[derive(Deserialize)]
    struct Installed {
        client_id: String,
        client_secret: Option<String>,
        auth_uri: Option<String>,
    }
    #[derive(Deserialize)]
    struct File {
        installed: Option<Installed>,
        web: Option<serde_json::Value>,
    }
    let f: File = serde_json::from_str(json).map_err(|_| tr!("This is not a Google OAuth credentials file"))?;
    let Some(i) = f.installed else {
        return Err(if f.web.is_some() {
            tr!("This client is a “Web application”: create a client of type “Desktop app”")
        } else {
            tr!("This is not a Google OAuth credentials file")
        });
    };
    if !i.client_id.ends_with(".apps.googleusercontent.com")
        || i.client_id.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_'))
    {
        return Err(tr!("Invalid Google Client ID"));
    }
    if let Some(u) = &i.auth_uri
        && !u.starts_with("https://accounts.google.com/")
    {
        return Err(tr!("The file does not point to Google's endpoints"));
    }
    Ok(AppClient { client_id: i.client_id, client_secret: i.client_secret.filter(|s| !s.is_empty()) })
}

/// Client ID of an app registered in Microsoft Entra (public client, no secret).
pub fn set_microsoft_client(client_id: &str) -> Result<(), String> {
    let id = client_id.trim();
    if !is_guid(id) {
        return Err(tr!("The Microsoft Application (client) ID has the format 00000000-0000-0000-0000-000000000000"));
    }
    let mut c = load_clients();
    c.microsoft = Some(AppClient { client_id: id.into(), client_secret: None });
    save_clients(&c)
}

fn is_guid(id: &str) -> bool {
    id.len() == 36 && id.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Fills in missing endpoints/scopes from the preset and validates the URLs:
/// https only (http allowed only towards loopback, for local tests).
pub fn normalize(s: &OAuthSettings) -> Result<OAuthSettings, String> {
    let mut s = s.clone();
    if let Some((auth, token, scope)) = preset(&s.provider) {
        if s.auth_url.trim().is_empty() {
            s.auth_url = auth.into();
        }
        if s.token_url.trim().is_empty() {
            s.token_url = token.into();
        }
        if s.scope.trim().is_empty() {
            s.scope = scope.into();
        }
    }
    if s.client_id.trim().is_empty() {
        // empty = the app's built-in credentials
        let c = app_client(&s.provider).ok_or_else(|| tr!("The OAuth Client ID is missing: import the app credentials or enter one"))?;
        s.client_id = c.client_id;
        s.client_secret = c.client_secret;
    }
    for u in [&s.auth_url, &s.token_url] {
        let parsed = Url::parse(u.trim()).map_err(|_| tr!("Invalid OAuth URL: {0}", u))?;
        let loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if parsed.scheme() != "https" && !(parsed.scheme() == "http" && loopback) {
            return Err(tr!("The OAuth endpoint must use https: {0}", u));
        }
    }
    s.client_secret = s.client_secret.filter(|c| !c.trim().is_empty());
    Ok(s)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn random_b64(n: usize) -> Result<String, String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

/// A single HTTP agent for the whole app: TLS configuration and system
/// certificates loaded once, connections reused.
fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into()
    })
    .clone()
}

fn token_request(s: &OAuthSettings, form: &[(&str, &str)]) -> Result<(String, u64, Option<String>), String> {
    let mut fields: Vec<(&str, &str)> = form.to_vec();
    fields.push(("client_id", s.client_id.trim()));
    if let Some(secret) = s.client_secret.as_deref() {
        fields.push(("client_secret", secret.trim()));
    }
    let mut resp = agent()
        .post(s.token_url.trim())
        .send_form(fields)
        .map_err(|e| tr!("Token request failed: {0}", e))?;
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let t: TokenResponse = serde_json::from_str(&body).map_err(|_| tr!("Invalid response from the OAuth server"))?;
    if let Some(err) = t.error {
        return Err(format!("OAuth: {err}{}", t.error_description.map(|d| format!(" — {d}")).unwrap_or_default()));
    }
    let access = t.access_token.ok_or_else(|| tr!("The OAuth server did not return an access token"))?;
    Ok((access, t.expires_in.unwrap_or(3600), t.refresh_token))
}

// ---------- tokens in memory ----------

struct Cached {
    token: String,
    until: Instant,
}

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static C: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Refresh tokens obtained but not saved yet (account being edited).
fn pending() -> &'static Mutex<HashMap<String, String>> {
    static P: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn remember(account_id: &str, access: String, expires_in: u64) {
    let until = Instant::now() + Duration::from_secs(expires_in.saturating_sub(60).max(30));
    cache().lock().unwrap().insert(account_id.to_string(), Cached { token: access, until });
}

/// Discards the cached access token (e.g. rejected by the server).
pub fn invalidate(account_id: &str) {
    cache().lock().unwrap().remove(account_id);
}

pub fn forget(account_id: &str) {
    cache().lock().unwrap().remove(account_id);
    pending().lock().unwrap().remove(account_id);
}

/// Refresh token waiting to be saved (after `authorize`).
pub fn take_pending(account_id: &str) -> Option<String> {
    pending().lock().unwrap().remove(account_id)
}

pub fn has_pending(account_id: &str) -> bool {
    pending().lock().unwrap().contains_key(account_id)
}

fn cached_token(account_id: &str) -> Option<String> {
    cache().lock().unwrap().get(account_id).filter(|c| c.until > Instant::now()).map(|c| c.token.clone())
}

/// One lock per account: at startup several connections ask for the token at
/// the same time, but only the first renews it (the others find the new one).
/// Avoids double requests and conflicts with providers that rotate the refresh token.
fn refresh_lock(account_id: &str) -> std::sync::Arc<Mutex<()>> {
    static L: OnceLock<Mutex<HashMap<String, std::sync::Arc<Mutex<()>>>>> = OnceLock::new();
    L.get_or_init(Default::default).lock().unwrap().entry(account_id.to_string()).or_default().clone()
}

/// Cross-process advisory lock per account: if the background daemon and the
/// GUI ever renew an OAuth2 token at the same time, only one exchanges the
/// refresh token (avoiding conflicts with providers that rotate it).
#[cfg(not(test))]
fn cross_process_lock(account_id: &str) -> Option<std::fs::File> {
    let dir = config::config_dir().ok()?;
    if !dir.is_dir() {
        return None;
    }
    let safe: String = account_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    if safe.is_empty() {
        return None;
    }
    let path = dir.join(format!(".oauth-{safe}.lock"));
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&path).ok()?;
    file.lock().ok()?;
    Some(file)
}

#[cfg(test)]
fn cross_process_lock(_account_id: &str) -> Option<std::fs::File> {
    None
}

/// Valid access token for the account (renewed with the refresh token if expired).
pub fn access_token(account: &Account) -> Result<String, String> {
    if let Some(t) = cached_token(&account.id) {
        return Ok(t);
    }
    let lock = refresh_lock(&account.id);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let _file_guard = cross_process_lock(&account.id);
    if let Some(t) = cached_token(&account.id) {
        return Ok(t);
    }
    let settings = normalize(account.oauth.as_ref().ok_or_else(|| tr!("OAuth configuration missing"))?)?;
    let refresh = match pending().lock().unwrap().get(&account.id).cloned() {
        Some(r) => r,
        None => {
            if account.fallback_password.is_some() {
                config::reload()
                    .account(&account.id)
                    .ok()
                    .and_then(|a| a.fallback_password.clone())
                    .or_else(|| account.fallback_password.clone())
                    .ok_or_else(|| tr!("Sign-in required: press “Sign in” in the settings"))?
            } else {
                config::secret_for(account).map_err(|_| tr!("Sign-in required: press “Sign in” in the settings"))?
            }
        }
    };
    let (access, expires, rotated) = token_request(&settings, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)])
        .map_err(|e| tr!("{0}\nSign in again from the account settings.", e))?;
    if let Some(new_refresh) = rotated.filter(|r| r != &refresh) {
        // some providers rotate the refresh token: save the new one
        if has_pending(&account.id) {
            pending().lock().unwrap().insert(account.id.clone(), new_refresh);
        } else if account.fallback_password.is_some() || !config::store_secret(&account.id, &new_refresh) {
            let mut cfg = config::reload();
            if let Some(a) = cfg.accounts.iter_mut().find(|a| a.id == account.id) {
                a.fallback_password = Some(new_refresh);
                let _ = config::save(&cfg);
            }
        }
    }
    remember(&account.id, access.clone(), expires);
    Ok(access)
}

// ---------- browser flow ----------

static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

fn page(ok: bool) -> String {
    let (title, text) = if ok {
        (tr!("Signed in"), tr!("You can close this tab and go back to Yatagarasu."))
    } else {
        (tr!("Sign-in failed"), tr!("Go back to Yatagarasu for the details."))
    };
    format!(
        "<!doctype html><html lang={}><meta charset=utf-8><title>Yatagarasu</title>\
<body style=\"font:15px system-ui;display:grid;place-items:center;height:90vh;color:#333\">\
<div style=\"text-align:center\"><h2>{title}</h2><p>{text}</p></div>",
        crate::i18n::lang()
    )
}

fn respond(mut stream: std::net::TcpStream, ok: bool) {
    let page = page(ok);
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nCache-Control: no-store\r\n\
         Connection: close\r\n\r\n{page}",
        page.len()
    );
}

/// Opens the browser on the consent page, waits for the redirect on loopback and
/// exchanges the code. The refresh token stays "pending" until the account is saved.
pub fn authorize(
    account_id: &str,
    settings: &OAuthSettings,
    login_hint: &str,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let s = normalize(settings)?;
    CANCEL.store(false, Ordering::SeqCst);
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{}/", listener.local_addr().map_err(|e| e.to_string())?.port());

    let verifier = random_b64(48)?;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_b64(24)?;
    let mut url = Url::parse(s.auth_url.trim()).map_err(|e| e.to_string())?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", s.client_id.trim())
            .append_pair("redirect_uri", &redirect)
            .append_pair("scope", s.scope.trim())
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        if !login_hint.is_empty() {
            q.append_pair("login_hint", login_hint);
        }
        if s.provider == "google" {
            // without these Google does not return the refresh token
            q.append_pair("access_type", "offline").append_pair("prompt", "consent");
        }
    }
    open(url.as_str())?;

    let deadline = Instant::now() + FLOW_TIMEOUT;
    let code = loop {
        if CANCEL.load(Ordering::SeqCst) {
            return Err(tr!("Sign-in cancelled"));
        }
        if Instant::now() > deadline {
            return Err(tr!("Timed out: sign-in not completed within 5 minutes"));
        }
        let (mut stream, _) = match listener.accept() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = vec![0u8; 8192];
        let mut len = 0;
        while len < buf.len() {
            match stream.read(&mut buf[len..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    len += n;
                    if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
            }
        }
        let head = String::from_utf8_lossy(&buf[..len]);
        let target = head.lines().next().and_then(|l| l.strip_prefix("GET ")).and_then(|l| l.split(' ').next()).unwrap_or("");
        let Ok(req) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            respond(stream, false);
            continue;
        };
        // unrelated requests (favicon…) or with a wrong state: ignored
        if query_param(&req, "state").as_deref() != Some(state.as_str()) {
            respond(stream, false);
            continue;
        }
        if let Some(err) = query_param(&req, "error") {
            respond(stream, false);
            let desc = query_param(&req, "error_description").map(|d| format!(" — {d}")).unwrap_or_default();
            return Err(tr!("Access denied: {0}{1}", err, desc));
        }
        match query_param(&req, "code") {
            Some(c) => {
                respond(stream, true);
                break c;
            }
            None => respond(stream, false),
        }
    };

    let (access, expires, refresh) = token_request(
        &s,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )?;
    let refresh = refresh.ok_or_else(|| tr!("The provider did not return a refresh token (offline access is needed)"))?;
    remember(account_id, access, expires);
    pending().lock().unwrap().insert(account_id.to_string(), refresh);
    Ok(())
}

/// SASL XOAUTH2 string (not encoded).
pub fn xoauth2(user: &str, token: &str) -> String {
    format!("user={user}\x01auth=Bearer {token}\x01\x01")
}

/// IMAP authenticator: on the first challenge it sends the credentials; if the
/// server answers with a JSON error, it sends an empty line to end the exchange.
pub struct XOAuth2 {
    pub user: String,
    pub token: String,
    sent: std::cell::Cell<bool>,
}

impl XOAuth2 {
    pub fn new(user: &str, token: &str) -> Self {
        Self { user: user.into(), token: token.into(), sent: Default::default() }
    }
}

impl imap::Authenticator for XOAuth2 {
    type Response = String;
    fn process(&self, _challenge: &[u8]) -> String {
        if self.sent.replace(true) {
            String::new()
        } else {
            xoauth2(&self.user, &self.token)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn insecure_endpoints_are_rejected() {
        let mut s = OAuthSettings { provider: "custom".into(), client_id: "id".into(), ..Default::default() };
        s.auth_url = "http://evil.test/auth".into();
        s.token_url = "https://ok.test/token".into();
        assert!(normalize(&s).is_err());
        s.auth_url = "https://ok.test/auth".into();
        assert!(normalize(&s).is_ok());
        let g = normalize(&OAuthSettings { provider: "google".into(), client_id: "x".into(), ..Default::default() }).unwrap();
        assert!(g.scope.starts_with("https://mail.google.com/"));
    }

    /// Full flow against a fake local OAuth server: the "browser" follows the
    /// redirect, the code is exchanged with PKCE verification, then the refresh.
    #[test]
    fn full_flow_with_pkce_and_refresh() {
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut challenge = String::new();
            for stream in srv.incoming().take(2) {
                let mut s = stream.unwrap();
                let mut buf = vec![0u8; 16384];
                let mut len = 0;
                loop {
                    let n = s.read(&mut buf[len..]).unwrap();
                    len += n;
                    let txt = String::from_utf8_lossy(&buf[..len]).to_string();
                    if let Some(i) = txt.find("\r\n\r\n") {
                        let cl: usize = txt.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                        if len >= i + 4 + cl {
                            break;
                        }
                    }
                }
                let body = String::from_utf8_lossy(&buf[..len]).split("\r\n\r\n").nth(1).unwrap().to_string();
                let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                let json = if form["grant_type"] == "authorization_code" {
                    challenge = rx.recv().unwrap();
                    let calc = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
                    assert_eq!(calc, challenge, "invalid PKCE");
                    assert_eq!(form["code"], "CODE123");
                    r#"{"access_token":"AT1","expires_in":1,"refresh_token":"RT1"}"#
                } else {
                    assert_eq!(form["refresh_token"], "RT1");
                    r#"{"access_token":"AT2","expires_in":3600}"#
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len());
            }
            let _ = challenge;
        });

        let settings = OAuthSettings {
            provider: "custom".into(),
            client_id: "client".into(),
            client_secret: None,
            auth_url: format!("http://127.0.0.1:{port}/auth"),
            token_url: format!("http://127.0.0.1:{port}/token"),
            scope: "mail".into(),
        };
        authorize("t1", &settings, "u@example.test", |auth| {
            let u = Url::parse(auth).unwrap();
            assert_eq!(query_param(&u, "code_challenge_method").as_deref(), Some("S256"));
            tx.send(query_param(&u, "code_challenge").unwrap()).unwrap();
            let redirect = query_param(&u, "redirect_uri").unwrap();
            let state = query_param(&u, "state").unwrap();
            std::thread::spawn(move || {
                // unrelated request with the wrong state: must be ignored
                let _ = ureq::get(&format!("{redirect}?code=EVIL&state=wrong")).call();
                let _ = ureq::get(&format!("{redirect}?code=CODE123&state={state}")).call();
            });
            Ok(())
        })
        .unwrap();
        assert!(has_pending("t1"));
        let account = Account { id: "t1".into(), oauth: Some(settings), ..Default::default() };
        // expires_in=1 → expired immediately (at least 30 s of margin): force the refresh
        cache().lock().unwrap().remove("t1");
        assert_eq!(access_token(&account).unwrap(), "AT2");
        assert_eq!(access_token(&account).unwrap(), "AT2"); // from the cache
        forget("t1");
    }

    #[test]
    fn app_credentials_are_validated() {
        let ok = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","client_secret":"GOCSPX-x","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","redirect_uris":["http://localhost"]}}"#;
        let Ok(c) = parse_google_client(ok) else { panic!("valid file rejected") };
        assert_eq!(c.client_id, "123-abc.apps.googleusercontent.com");
        assert_eq!(c.client_secret.as_deref(), Some("GOCSPX-x"));
        // "Web application" client: non-loopback redirect, not acceptable
        assert!(parse_google_client(r#"{"web":{"client_id":"1.apps.googleusercontent.com"}}"#).err().unwrap().contains("Desktop app"));
        assert!(parse_google_client(r#"{"installed":{"client_id":"x.evil.com"}}"#).is_err());
        assert!(parse_google_client(r#"{"installed":{"client_id":"1.apps.googleusercontent.com","auth_uri":"https://evil.example/auth"}}"#).is_err());
        assert!(parse_google_client("not json").is_err());
        assert!(is_guid("0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0"));
        assert!(!is_guid("0b1c2d3e4f5061728394a5b6c7d8e9f0"));
        assert!(!is_guid("zb1c2d3e-4f50-6172-8394-a5b6c7d8e9f0"));
    }

    #[test]
    fn xoauth2_string() {
        assert_eq!(xoauth2("a@b.c", "tok"), "user=a@b.c\x01auth=Bearer tok\x01\x01");
    }
}
