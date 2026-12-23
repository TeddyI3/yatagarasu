//! Persistent configuration: accounts and AI providers.
//! The file lives in `<config_dir>/yatagarasu/config.json`; passwords and OAuth
//! tokens go to the system keyring (Secret Service / Keychain / Credential Manager).

use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};

const KEYRING_SERVICE: &str = "yatagarasu";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// Implicit TLS (IMAP 993 / SMTP 465)
    #[default]
    Tls,
    /// STARTTLS (IMAP 143 / SMTP 587)
    Starttls,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    #[default]
    Password,
    /// XOAUTH2 with tokens obtained from the browser (Gmail, Microsoft 365…)
    Oauth2,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OAuthSettings {
    /// google | microsoft | custom
    pub provider: String,
    pub client_id: String,
    /// Google desktop apps have one (it is not really secret); Microsoft does not.
    pub client_secret: Option<String>,
    pub auth_url: String,
    pub token_url: String,
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub email: String,
    pub username: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: Security,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: Security,
    pub auth: AuthKind,
    pub oauth: Option<OAuthSettings>,
    /// Signature added to new messages.
    pub signature: String,
    /// Password (or refresh token) only if the system keyring is not available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    /// Command line, e.g. `claude -p --tools ""` or `ollama run llama3.2`.
    /// Placeholders: `{prompt_file}` (private file with the prompt) and `{prompt}`
    /// (argument); without placeholders the prompt is written to stdin.
    pub command: String,
    /// Run isolated with bubblewrap (Linux): no access to home, keyring, D-Bus.
    #[serde(default = "yes")]
    pub sandbox: bool,
    /// Extra folders accessible when isolated.
    #[serde(default)]
    pub allow: Vec<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub accounts: Vec<Account>,
    /// v0.1 format (a single account): migrated into `accounts` when read.
    #[serde(skip_serializing)]
    pub account: Option<Account>,
    pub providers: Vec<AiProvider>,
    pub default_provider: Option<String>,
    /// Style instructions added to every request (tone, signature, language…)
    pub ai_style: String,
    /// System notifications for new mail (IMAP IDLE).
    #[serde(default = "yes")]
    pub notifications: bool,
    /// System notifications for what needs the user: a refused sign-in, a daemon that stopped.
    #[serde(default = "yes")]
    pub alerts: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            accounts: vec![],
            account: None,
            providers: vec![],
            default_provider: None,
            ai_style: String::new(),
            notifications: true,
            alerts: true,
        }
    }
}

impl AppConfig {
    pub fn account(&self, id: &str) -> Result<&Account, String> {
        self.accounts.iter().find(|a| a.id == id).ok_or_else(|| tr!("Account not found"))
    }
}

pub fn config_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| tr!("Cannot determine the configuration folder"))?;
    Ok(base.join("yatagarasu"))
}

fn config_path() -> Result<PathBuf, String> {
    Ok(config_dir()?.join("config.json"))
}


/// Readable, unique id for a new account.
pub fn new_account_id(existing: &[Account]) -> String {
    (1..).map(|n| format!("acc{n}")).find(|id| existing.iter().all(|a| &a.id != id)).unwrap()
}

/// In-memory configuration: read from disk only once and updated on every
/// `save`. Yatagarasu is the only writer of the file, and the configuration is
/// needed by every IMAP command: reading and parsing it each time cost I/O.
fn memory() -> &'static std::sync::RwLock<Option<AppConfig>> {
    static M: std::sync::OnceLock<std::sync::RwLock<Option<AppConfig>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

pub fn load() -> AppConfig {
    // in tests the configuration folder changes from one test to the next
    #[cfg(not(test))]
    if let Some(c) = memory().read().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return c.clone();
    }
    let cfg = load_from_disk();
    *memory().write().unwrap_or_else(|p| p.into_inner()) = Some(cfg.clone());
    cfg
}

/// Re-reads the configuration from disk (used by the background daemon after
/// the GUI updates accounts or preferences, and before saving a rotated
/// fallback OAuth refresh token).
pub fn reload() -> AppConfig {
    known_secrets().lock().unwrap_or_else(|p| p.into_inner()).clear();
    let cfg = load_from_disk();
    *memory().write().unwrap_or_else(|p| p.into_inner()) = Some(cfg.clone());
    cfg
}

fn load_from_disk() -> AppConfig {
    let mut cfg: AppConfig = match config_path().ok().and_then(|p| fs::read_to_string(p).ok()) {
        Some(s) => serde_json::from_str(&s).unwrap_or_default(),
        // first run: suggest the AI CLI that is on the computer
        None => {
            let p = crate::ai::default_provider();
            AppConfig { default_provider: p.as_ref().map(|p| p.id.clone()), providers: p.into_iter().collect(), ..Default::default() }
        }
    };
    if let Some(mut legacy) = cfg.account.take()
        && cfg.accounts.is_empty() {
            legacy.id = "acc1".into();
            cfg.accounts.push(legacy);
        }
    let mut seen = std::collections::HashSet::new();
    for i in 0..cfg.accounts.len() {
        if cfg.accounts[i].id.is_empty() || !seen.insert(cfg.accounts[i].id.clone()) {
            let id = new_account_id(&cfg.accounts);
            cfg.accounts[i].id = id.clone();
            seen.insert(id);
        }
    }
    let dropped = crate::ai::drop_unused_default(&mut cfg.providers, &mut cfg.default_provider);
    if crate::ai::upgrade_legacy(&mut cfg.providers) || dropped {
        let _ = save(&cfg);
    }
    cfg
}

/// Atomic write: temporary file created with 0600 permissions, then `rename`.
/// There is no moment when the config (which may contain the password) is
/// readable by other users (AUD-006).
pub fn save(cfg: &AppConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    write_private_file("config.json", json.as_bytes())?;
    *memory().write().unwrap_or_else(|p| p.into_inner()) = Some(cfg.clone());
    Ok(())
}

/// Atomic write of a private file in the configuration folder: temporary file
/// created with 0600 permissions, then `rename`.
pub fn write_private_file(name: &str, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = config_dir()?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(&tmp, dir.join(name)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// `true` if the secret is stored in the file because the keyring is not available.
pub fn uses_fallback_password(account: &Account) -> bool {
    account.fallback_password.is_some()
}

/// Saves the secret (password or refresh token) in the keyring. Returns `false`
/// if the keyring is not available: the caller keeps it in the file (0600).
pub fn store_secret(account_id: &str, secret: &str) -> bool {
    let ok = keyring::Entry::new(KEYRING_SERVICE, &keyring_user(account_id))
        .and_then(|e| e.set_password(secret))
        .is_ok();
    known_secrets().lock().unwrap_or_else(|p| p.into_inner()).remove(account_id);
    ok
}

/// Accounts whose secret has already been found: `has_secret` does not repeat
/// the D-Bus call to the keyring every time the UI starts. Only successes are
/// remembered, so a keyring unlocked later is noticed.
fn known_secrets() -> &'static Mutex<std::collections::HashSet<String>> {
    static K: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    K.get_or_init(Default::default)
}

/// `true` if there is a usable secret (keyring or fallback file).
pub fn has_secret(account: &Account) -> bool {
    if account.fallback_password.is_some() || known_secrets().lock().unwrap_or_else(|p| p.into_inner()).contains(&account.id) {
        return true;
    }
    let ok = secret_for(account).is_ok();
    if ok {
        known_secrets().lock().unwrap_or_else(|p| p.into_inner()).insert(account.id.clone());
    }
    ok
}

pub fn delete_secret(account: &Account) {
    known_secrets().lock().unwrap_or_else(|p| p.into_inner()).remove(&account.id);
    if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, &keyring_user(&account.id)) {
        let _ = e.delete_credential();
    }
}

fn keyring_user(account_id: &str) -> String {
    format!("account:{account_id}")
}

/// Password (password accounts) or refresh token (OAuth2).
pub fn secret_for(account: &Account) -> Result<String, String> {
    if let Some(p) = &account.fallback_password {
        return Ok(p.clone());
    }
    let entry = |user: &str| keyring::Entry::new(KEYRING_SERVICE, user);
    match entry(&keyring_user(&account.id)).and_then(|e| e.get_password()) {
        Ok(s) => Ok(s),
        Err(e) => {
            // v0.1 stored the password under the user name: migrate it to the per-account key
            let legacy = entry(&account.username).and_then(|l| l.get_password().map(|p| (l, p)));
            match legacy {
                Ok((l, p)) => {
                    if store_secret(&account.id, &p) {
                        let _ = l.delete_credential();
                    }
                    Ok(p)
                }
                Err(_) => Err(tr!("Credentials not found in the keyring: {0}", e)),
            }
        }
    }
}
