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
    sync::{Mutex, MutexGuard, OnceLock},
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

/// Sign-ins authorized in the settings and not saved yet: apart from the saved
/// account, and reachable only with the ticket `authorize` returned.
#[derive(Default)]
struct SignIns {
    /// number of the last sign-in started or cancelled: only that one can end
    attempt: u64,
    pending: HashMap<String, Pending>,
}

struct Pending {
    ticket: u64,
    refresh: String,
    access: Option<Cached>,
    /// as authorized: the token is renewed only where it was issued
    settings: OAuthSettings,
}

/// A leaf lock, like the one of the cache: never both held, nor across I/O.
fn sign_ins() -> MutexGuard<'static, SignIns> {
    static S: OnceLock<Mutex<SignIns>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

fn cached(token: String, expires_in: u64) -> Cached {
    Cached { token, until: Instant::now() + Duration::from_secs(expires_in.saturating_sub(60).max(30)) }
}

fn remember(account_id: &str, access: String, expires_in: u64) {
    cache().lock().unwrap().insert(account_id.to_string(), cached(access, expires_in));
}

/// Discards the cached access tokens (e.g. rejected by the server).
pub fn invalidate(account_id: &str) {
    cache().lock().unwrap().remove(account_id);
    if let Some(p) = sign_ins().pending.get_mut(account_id) {
        p.access = None;
    }
}

pub fn forget(account_id: &str) {
    cache().lock().unwrap().remove(account_id);
    sign_ins().pending.remove(account_id);
}

/// Drops the sign-in with this ticket; a newer one stays.
pub fn discard(account_id: &str, ticket: u64) {
    let mut s = sign_ins();
    if s.pending.get(account_id).is_some_and(|p| p.ticket == ticket) {
        s.pending.remove(account_id);
    }
}

/// Refresh token waiting to be saved (after `authorize`); it stays pending.
pub fn pending_refresh(account_id: &str, ticket: u64) -> Option<String> {
    sign_ins().pending.get(account_id).filter(|p| p.ticket == ticket).map(|p| p.refresh.clone())
}

/// Access token of a sign-in not saved yet: never the one of the saved account.
pub fn pending_token(account_id: &str, ticket: u64) -> Result<String, String> {
    let gone = || tr!("Sign-in required: press “Sign in” in the settings");
    let (refresh, settings) = {
        let s = sign_ins();
        let p = s.pending.get(account_id).filter(|p| p.ticket == ticket).ok_or_else(gone)?;
        if let Some(c) = p.access.as_ref().filter(|c| c.until > Instant::now()) {
            return Ok(c.token.clone());
        }
        (p.refresh.clone(), p.settings.clone())
    };
    let (access, expires, rotated) = token_request(&settings, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)])
        .map_err(|e| tr!("{0}\nSign in again from the account settings.", e))?;
    let mut s = sign_ins();
    // discarded or replaced meanwhile: nothing comes back
    let p = s.pending.get_mut(account_id).filter(|p| p.ticket == ticket).ok_or_else(gone)?;
    if p.refresh == refresh {
        p.access = Some(cached(access.clone(), expires));
        if let Some(r) = rotated {
            p.refresh = r;
        }
    }
    Ok(access)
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

/// Runs `f` while no token of the account is being renewed, here or in the
/// daemon. `f` must not call `access_token`.
pub fn exclusive<T>(account_id: &str, f: impl FnOnce() -> T) -> T {
    let lock = refresh_lock(account_id);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let _file_guard = cross_process_lock(account_id);
    f()
}

/// Whether the secret saved for `now` belongs to the sign-in `then` asks with.
fn same_sign_in(now: &Account, then: &Account) -> bool {
    let issuer = |a: &Account| {
        a.oauth.as_ref().map(|o| {
            // an empty URL or client ID is the preset's
            let o = normalize(o).unwrap_or_else(|_| o.clone());
            (o.token_url.trim().to_string(), o.client_id.trim().to_string())
        })
    };
    now.auth == then.auth && now.username.trim() == then.username.trim() && issuer(now) == issuer(then)
}

/// The account that says where the secret is now, in the file or in the keyring:
/// the one on disk, if there is one. Saved anew while a renewal waited, it may be
/// of another sign-in: its secret does not go where the old one was issued.
fn secret_holder<'a>(now: Option<&'a Account>, then: &'a Account) -> Result<&'a Account, String> {
    match now {
        Some(a) if !same_sign_in(a, then) => Err(tr!("Sign-in required: press “Sign in” in the settings")),
        Some(a) => Ok(a),
        None => Ok(then),
    }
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
    let cfg = config::on_disk();
    let holder = secret_holder(cfg.account(&account.id).ok(), account)?;
    let refresh = match &holder.fallback_password {
        Some(r) => r.clone(),
        None => config::secret_for(holder).map_err(|_| tr!("Sign-in required: press “Sign in” in the settings"))?,
    };
    let (access, expires, rotated) = token_request(&settings, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)])
        .map_err(|e| tr!("{0}\nSign in again from the account settings.", e))?;
    if let Some(new_refresh) = rotated.filter(|r| r != &refresh) {
        // some providers rotate the refresh token: save the new one
        if holder.fallback_password.is_some() || !config::store_secret(&account.id, &new_refresh) {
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

pub fn cancel() {
    sign_ins().attempt += 1;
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
/// exchanges the code. The refresh token stays "pending" until the account is
/// saved; the returned ticket is needed to use it.
pub fn authorize(
    account_id: &str,
    settings: &OAuthSettings,
    login_hint: &str,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<u64, String> {
    let s = normalize(settings)?;
    let ticket = {
        let mut ins = sign_ins();
        ins.attempt += 1;
        ins.attempt
    };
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
        if sign_ins().attempt != ticket {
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
    // checked and inserted under one lock: after `cancel` returns, nothing more goes in
    let mut ins = sign_ins();
    if ins.attempt != ticket {
        return Err(tr!("Sign-in cancelled"));
    }
    ins.pending.insert(account_id.to_string(), Pending { ticket, refresh, access: Some(cached(access, expires)), settings: s });
    Ok(ticket)
}

/// A sign-in without the browser, with a ticket of the test's choosing: the
/// shared attempt number stays as it is.
#[cfg(test)]
pub(crate) fn plant(account_id: &str, ticket: u64, refresh: &str) {
    let p = Pending { ticket, refresh: refresh.into(), access: None, settings: Default::default() };
    sign_ins().pending.insert(account_id.into(), p);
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

    /// The attempt number is one for the whole app: sign-ins are tried one test at a time.
    fn serial() -> MutexGuard<'static, ()> {
        static M: Mutex<()> = Mutex::new(());
        M.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A fake local OAuth token endpoint: `answer` turns the form into the JSON reply.
    fn server(mut answer: impl FnMut(HashMap<String, String>) -> String + Send + 'static) -> OAuthSettings {
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in srv.incoming() {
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
                let json = answer(url::form_urlencoded::parse(body.as_bytes()).into_owned().collect());
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len());
            }
        });
        OAuthSettings {
            provider: "custom".into(),
            client_id: "client".into(),
            client_secret: None,
            auth_url: format!("http://127.0.0.1:{port}/auth"),
            token_url: format!("http://127.0.0.1:{port}/token"),
            scope: "mail".into(),
        }
    }

    /// Gives RT1 for the code, then AT2 for RT1.
    fn plain() -> OAuthSettings {
        server(|form| {
            if form["grant_type"] == "authorization_code" {
                r#"{"access_token":"AT1","expires_in":3600,"refresh_token":"RT1"}"#.into()
            } else {
                assert_eq!(form["refresh_token"], "RT1");
                r#"{"access_token":"AT2","expires_in":3600}"#.into()
            }
        })
    }

    /// The "browser" follows the redirect.
    fn browser(auth: &str) -> Result<(), String> {
        let u = Url::parse(auth).unwrap();
        let redirect = query_param(&u, "redirect_uri").unwrap();
        let state = query_param(&u, "state").unwrap();
        std::thread::spawn(move || {
            // unrelated request with the wrong state: must be ignored
            let _ = ureq::get(&format!("{redirect}?code=EVIL&state=wrong")).call();
            let _ = ureq::get(&format!("{redirect}?code=CODE123&state={state}")).call();
        });
        Ok(())
    }

    fn sign_in(id: &str, s: &OAuthSettings) -> Result<u64, String> {
        authorize(id, s, "u@example.test", browser)
    }

    /// A saved account, its refresh token in the file: the keyring is not touched.
    fn saved(id: &str, s: &OAuthSettings) -> Account {
        Account { id: id.into(), oauth: Some(s.clone()), fallback_password: Some("SAVED".into()), ..Default::default() }
    }

    fn is_pending(id: &str) -> bool {
        sign_ins().pending.contains_key(id)
    }

    #[test]
    fn full_flow_with_pkce_and_refresh() {
        let _one = serial();
        let (tx, rx) = mpsc::channel::<String>();
        let settings = server(move |form| {
            if form["grant_type"] == "authorization_code" {
                let calc = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
                assert_eq!(calc, rx.recv().unwrap(), "invalid PKCE");
                assert_eq!(form["code"], "CODE123");
                r#"{"access_token":"AT1","expires_in":3600,"refresh_token":"RT1"}"#.into()
            } else {
                assert_eq!(form["refresh_token"], "RT1");
                r#"{"access_token":"AT2","expires_in":3600}"#.into()
            }
        });
        let ticket = authorize("t1", &settings, "u@example.test", |auth| {
            let u = Url::parse(auth).unwrap();
            assert_eq!(query_param(&u, "code_challenge_method").as_deref(), Some("S256"));
            tx.send(query_param(&u, "code_challenge").unwrap()).unwrap();
            browser(auth)
        })
        .unwrap();
        assert_eq!(cached_token("t1"), None, "nothing for the saved account");
        assert_eq!(pending_token("t1", ticket).unwrap(), "AT1");
        invalidate("t1");
        assert_eq!(pending_token("t1", ticket).unwrap(), "AT2");
        assert_eq!(pending_token("t1", ticket).unwrap(), "AT2"); // kept
        assert_eq!(cached_token("t1"), None);
        forget("t1");
        assert!(!is_pending("t1"));
    }

    #[test]
    fn a_pending_sign_in_leaves_the_saved_account_alone() {
        let _one = serial();
        let settings = server(|form| {
            if form["grant_type"] == "authorization_code" {
                r#"{"access_token":"NEW","expires_in":3600,"refresh_token":"RT1"}"#.into()
            } else {
                assert_eq!(form["refresh_token"], "SAVED");
                r#"{"access_token":"OLD2","expires_in":3600,"refresh_token":"ROTATED"}"#.into()
            }
        });
        let ticket = sign_in("t2", &settings).unwrap();
        let account = saved("t2", &settings);
        remember("t2", "OLD".into(), 3600);
        assert_eq!(access_token(&account).unwrap(), "OLD");
        cache().lock().unwrap().remove("t2");
        assert_eq!(access_token(&account).unwrap(), "OLD2");
        assert_eq!(pending_refresh("t2", ticket).as_deref(), Some("RT1"));
        forget("t2");
    }

    #[test]
    fn cancel_during_the_token_exchange_leaves_nothing() {
        let _one = serial();
        let settings = server(|_| {
            cancel();
            r#"{"access_token":"AT1","expires_in":3600,"refresh_token":"RT1"}"#.into()
        });
        assert_eq!(sign_in("t3", &settings).unwrap_err(), tr!("Sign-in cancelled"));
        assert!(!is_pending("t3"));
    }

    #[test]
    fn a_newer_sign_in_supersedes_the_older() {
        let _one = serial();
        let settings = plain();
        let mut newer = 0;
        let older = authorize("t4", &settings, "", |_| {
            newer = sign_in("t4", &settings)?;
            Ok(())
        });
        assert_eq!(older.unwrap_err(), tr!("Sign-in cancelled"));
        assert_eq!(pending_refresh("t4", newer).as_deref(), Some("RT1"));
        forget("t4");
    }

    #[test]
    fn only_the_ticket_reads_or_discards_a_sign_in() {
        let _one = serial();
        let settings = plain();
        let old = sign_in("t5", &settings).unwrap();
        let new = sign_in("t5", &settings).unwrap();
        discard("t5", old);
        assert_eq!(pending_refresh("t5", new).as_deref(), Some("RT1"));
        for (id, ticket) in [("t5", old), ("other", new)] {
            assert_eq!(pending_refresh(id, ticket), None);
            assert!(pending_token(id, ticket).is_err());
        }
        discard("t5", new);
        assert!(!is_pending("t5"));
        assert!(pending_token("t5", new).is_err());
    }

    #[test]
    fn a_sign_in_discarded_during_its_renewal_stays_discarded() {
        let _one = serial();
        let held = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ticket = held.clone();
        let settings = server(move |form| {
            if form["grant_type"] == "refresh_token" {
                discard("t6", ticket.load(std::sync::atomic::Ordering::SeqCst));
            }
            r#"{"access_token":"AT","expires_in":3600,"refresh_token":"RT1"}"#.into()
        });
        let ticket = sign_in("t6", &settings).unwrap();
        held.store(ticket, std::sync::atomic::Ordering::SeqCst);
        invalidate("t6");
        assert!(pending_token("t6", ticket).is_err());
        assert!(!is_pending("t6"));
    }

    #[test]
    fn exclusive_waits_for_a_renewal_in_flight() {
        let (asked, at_server) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let settings = server(move |_| {
            asked.send(()).unwrap();
            released.recv().unwrap();
            r#"{"access_token":"AT","expires_in":3600}"#.into()
        });
        let account = saved("t7", &settings);
        let renewal = std::thread::spawn(move || access_token(&account));
        at_server.recv().unwrap();
        let (done, is_done) = mpsc::channel();
        std::thread::spawn(move || exclusive("t7", || done.send(cached_token("t7")).unwrap()));
        assert!(is_done.recv_timeout(Duration::from_millis(200)).is_err(), "ran during the renewal");
        release.send(()).unwrap();
        assert_eq!(is_done.recv_timeout(Duration::from_secs(5)).unwrap().as_deref(), Some("AT"));
        assert_eq!(renewal.join().unwrap().unwrap(), "AT");
        forget("t7");
    }

    #[test]
    fn a_secret_saved_anew_is_not_for_the_old_sign_in() {
        let oauth = OAuthSettings { provider: "google".into(), client_id: "c".into(), ..Default::default() };
        let then = Account { auth: config::AuthKind::Oauth2, username: "u".into(), oauth: Some(oauth.clone()), ..Default::default() };
        let with = |f: fn(&mut OAuthSettings)| {
            let mut o = oauth.clone();
            f(&mut o);
            Account { oauth: Some(o), ..then.clone() }
        };
        assert!(same_sign_in(&then, &then));
        // the preset written out is not a change
        assert!(same_sign_in(&with(|o| o.token_url = "https://oauth2.googleapis.com/token".into()), &then));
        assert!(!same_sign_in(&with(|o| o.token_url = "https://other.test/token".into()), &then));
        assert!(!same_sign_in(&with(|o| o.client_id = "other".into()), &then));
        assert!(!same_sign_in(&Account { username: "other".into(), ..then.clone() }, &then));
        assert!(!same_sign_in(&Account { auth: config::AuthKind::Password, ..then.clone() }, &then));

        // the secret is looked for where the account keeps it now, not where it was
        let in_file = Account { fallback_password: Some("OLD".into()), ..then.clone() };
        assert!(secret_holder(Some(&then), &in_file).unwrap().fallback_password.is_none());
        assert_eq!(secret_holder(Some(&in_file), &then).unwrap().fallback_password.as_deref(), Some("OLD"));
        assert_eq!(secret_holder(None, &in_file).unwrap().fallback_password.as_deref(), Some("OLD"));
        assert!(secret_holder(Some(&Account { username: "other".into(), ..then.clone() }), &then).is_err());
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
