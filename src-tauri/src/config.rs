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

/// An AI provider: a command, or a service with a key. The key is not here,
/// so that it cannot reach the interface with the rest: see `ai_key`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    /// `command`, or the kind of an adapter (`ai/adapters.rs`). A text and not
    /// an enum: with an unknown kind the rest of the file must still be read.
    pub kind: String,
    /// Address of the service, only if the user chooses it.
    pub endpoint: String,
    pub model: String,
    /// Command line, e.g. `claude -p --tools ""` or `ollama run llama3.2`.
    /// Placeholders: `{prompt_file}` (private file with the prompt) and `{prompt}`
    /// (argument); without placeholders the prompt is written to stdin.
    pub command: String,
    /// Run isolated with bubblewrap (Linux): no access to home, keyring, D-Bus.
    pub sandbox: bool,
    /// Extra folders accessible when isolated.
    pub allow: Vec<String>,
}

impl Default for AiProvider {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: "command".into(),
            endpoint: String::new(),
            model: String::new(),
            command: String::new(),
            sandbox: true,
            allow: vec![],
        }
    }
}

impl AiProvider {
    pub fn is_command(&self) -> bool {
        self.kind == "command"
    }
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
    /// Keys of the AI services, by provider, only if the system keyring is not available.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ai_keys: std::collections::BTreeMap<String, String>,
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
            ai_keys: Default::default(),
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
        // the tests never use the configuration of who runs them
        .or_else(|| cfg!(test).then(|| std::env::temp_dir().join(format!("yata-tests-{}", std::process::id()))))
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
/// `save`, because every IMAP command needs it. The daemon writes the file too,
/// so this copy can be old: it is for reading, changes go through `update`.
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
    let cfg = load_from_disk().unwrap_or_default();
    *memory().write().unwrap_or_else(|p| p.into_inner()) = Some(cfg.clone());
    cfg
}

/// Re-reads the configuration from disk (used by the background daemon after
/// the GUI updates accounts or preferences, and before saving a rotated
/// fallback OAuth refresh token). A file that cannot be read does not replace
/// what is in memory: the next save would write it back without the accounts.
pub fn reload() -> AppConfig {
    known_secrets().lock().unwrap_or_else(|p| p.into_inner()).clear();
    let disk = load_from_disk();
    let mut memory = memory().write().unwrap_or_else(|p| p.into_inner());
    let cfg = reloaded(disk, memory.take());
    *memory = Some(cfg.clone());
    cfg
}

/// The configuration as it is on disk, without replacing the one in memory: a
/// save made meanwhile stays in it.
pub fn on_disk() -> AppConfig {
    load_from_disk().unwrap_or_else(load)
}

/// Changes the configuration: what is on disk now, with only the change of `f`.
/// The app and the daemon write the same file, one at a time. An error of `f`
/// saves nothing. `f` must not renew tokens, call `update` or use the keyring,
/// which may wait for the user. A file that cannot be read is set aside, not lost.
pub fn update<T>(f: impl FnOnce(&mut AppConfig) -> Result<T, String>) -> Result<T, String> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _guard = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let _file_guard = lock_file(".config.lock");
    let damaged = load_from_disk().is_none();
    let mut cfg = reload();
    let done = f(&mut cfg)?;
    let aside = config_path()?.with_extension("json.damaged");
    let moved = damaged && fs::rename(config_path()?, &aside).is_ok();
    if let Err(e) = save(&cfg) {
        if moved {
            let _ = fs::rename(&aside, config_path()?);
        }
        return Err(e);
    }
    Ok(done)
}

/// Advisory lock between the app and the daemon, held until the file is dropped.
/// `None` if it cannot be had: no folder yet, or a file system without locks.
pub fn lock_file(name: &str) -> Option<fs::File> {
    let dir = config_dir().ok().filter(|d| d.is_dir())?;
    let mut opts = fs::OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(dir.join(name)).ok()?;
    file.lock().ok()?;
    Some(file)
}

fn reloaded(disk: Option<AppConfig>, memory: Option<AppConfig>) -> AppConfig {
    disk.or(memory).unwrap_or_default()
}

/// The text of the file: `Ok(None)` if there is none yet, an error if it is there but cannot be read.
fn read_config(path: &std::path::Path) -> std::io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `None` if the file is there but cannot be read or is damaged.
fn load_from_disk() -> Option<AppConfig> {
    let text = match config_path() {
        Ok(p) => read_config(&p).ok()?,
        Err(_) => None,
    };
    let mut cfg: AppConfig = match text {
        Some(s) => serde_json::from_str(&s).ok()?,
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
    // not written here: reading takes no lock. The next `update` saves them
    crate::ai::drop_unused_default(&mut cfg.providers, &mut cfg.default_provider);
    crate::ai::upgrade_legacy(&mut cfg.providers);
    Some(cfg)
}

/// Atomic write: temporary file created with 0600 permissions, then `rename`.
/// There is no moment when the config (which may contain the password) is
/// readable by other users (AUD-006). Private: whoever changes something uses `update`.
fn save(cfg: &AppConfig) -> Result<(), String> {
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

// ---------- keys of the AI services ----------

/// The system keyring; in tests, a map in memory: they must not touch the user's.
mod vault {
    pub use store::*;

    #[cfg(not(test))]
    mod store {
        fn entry(user: &str) -> keyring::Result<keyring::Entry> {
            keyring::Entry::new(super::super::KEYRING_SERVICE, user)
        }
        pub fn get(user: &str) -> Option<String> {
            entry(user).and_then(|e| e.get_password()).ok()
        }
        pub fn set(user: &str, secret: &str) -> bool {
            entry(user).and_then(|e| e.set_password(secret)).is_ok()
        }
        pub fn delete(user: &str) {
            let _ = entry(user).and_then(|e| e.delete_credential());
        }
    }
    #[cfg(test)]
    mod store {
        use std::{collections::HashMap, sync::Mutex};
        static KEYS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
        pub fn get(user: &str) -> Option<String> {
            KEYS.lock().unwrap().as_ref()?.get(user).cloned()
        }
        /// a user with "nokeyring" in the name stands for a missing keyring
        pub fn set(user: &str, secret: &str) -> bool {
            let works = !user.contains("nokeyring");
            if works {
                KEYS.lock().unwrap().get_or_insert_default().insert(user.into(), secret.into());
            }
            works
        }
        pub fn delete(user: &str) {
            KEYS.lock().unwrap().get_or_insert_default().remove(user);
        }
    }
}

fn ai_keyring_user(provider_id: &str) -> String {
    format!("ai:{provider_id}")
}

/// Key of an AI service, for the request only: never sent to the interface.
pub fn ai_key(provider_id: &str) -> Option<String> {
    load().ai_key(provider_id)
}

impl AppConfig {
    pub fn ai_key(&self, provider_id: &str) -> Option<String> {
        self.ai_keys.get(provider_id).cloned().or_else(|| vault::get(&ai_keyring_user(provider_id)))
    }

    /// Stores a key in the keyring or, without one, in the file (0600) at the next `save`.
    pub fn set_ai_key(&mut self, provider_id: &str, key: &str) {
        if vault::set(&ai_keyring_user(provider_id), key) {
            self.ai_keys.remove(provider_id);
        } else {
            self.ai_keys.insert(provider_id.into(), key.into());
        }
    }

    pub fn delete_ai_key(&mut self, provider_id: &str) {
        vault::delete(&ai_keyring_user(provider_id));
        self.ai_keys.remove(provider_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_that_cannot_be_read_does_not_drop_the_accounts() {
        let with = |id: &str| AppConfig { accounts: vec![Account { id: id.into(), ..Default::default() }], ..Default::default() };
        let ids = |c: AppConfig| c.accounts.into_iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids(reloaded(None, Some(with("acc1")))), ["acc1"]);
        assert_eq!(ids(reloaded(Some(with("acc2")), Some(with("acc1")))), ["acc2"]);
        assert!(reloaded(None, None).accounts.is_empty());

        let dir = std::env::temp_dir().join(format!("yata-config-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(read_config(&dir.join("absent.json")).unwrap().is_none());
        assert!(read_config(&dir).is_err()); // it is there, but it is not a file
        fs::remove_dir(&dir).unwrap();
    }

    /// In a process of its own, with its own configuration folder.
    #[test]
    fn a_change_keeps_what_others_wrote() {
        const DIR: &str = "YATA_CONFIG_TEST";
        let Some(dir) = std::env::var_os(DIR) else {
            let dir = std::env::temp_dir().join(format!("yata-update-{}", std::process::id()));
            fs::create_dir_all(dir.join("yatagarasu")).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "config::tests::a_change_keeps_what_others_wrote", "--nocapture"])
                .env(DIR, &dir)
                .env("XDG_CONFIG_HOME", &dir)
                .output()
                .unwrap();
            fs::remove_dir_all(&dir).unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"), "the test was not found by its name");
            return;
        };
        assert!(config_dir().unwrap().starts_with(&dir));
        let account = |id: String| Account { id, fallback_password: Some("OLD".into()), ..Default::default() };
        let token = |c: &AppConfig| c.account("acc1").unwrap().fallback_password.clone().unwrap();
        fn set(f: impl FnOnce(&mut AppConfig)) {
            update(|c| {
                f(c);
                Ok(())
            })
            .unwrap();
        }
        set(|c| c.accounts.push(account("acc1".into())));

        // the daemon renews the token: it writes the file, not the memory of this process
        let path = config_path().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("OLD", "NEW")).unwrap();
        assert_eq!(token(memory().read().unwrap().as_ref().unwrap()), "OLD");
        set(|c| c.notifications = !c.notifications);
        assert_eq!(token(&on_disk()), "NEW");
        assert_eq!(token(memory().read().unwrap().as_ref().unwrap()), "NEW");

        // a change that fails saves nothing
        assert!(update(|c| { c.accounts.clear(); Err::<(), _>("no".to_string()) }).is_err());
        assert_eq!(on_disk().accounts.len(), 1);

        // the other process has the lock: the change waits, and sees what was written meanwhile
        let other = lock_file(".config.lock").unwrap();
        let waiting = std::thread::spawn(|| set(|c| c.alerts = !c.alerts));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!waiting.is_finished());
        fs::write(&path, fs::read_to_string(&path).unwrap().replace("NEW", "NEWER")).unwrap();
        drop(other);
        waiting.join().unwrap();
        assert_eq!(token(&on_disk()), "NEWER");

        // many at once: none is lost
        std::thread::scope(|s| {
            for t in 0..4 {
                s.spawn(move || (0..10).for_each(|n| set(|c| c.accounts.push(account(format!("t{t}-{n}"))))));
            }
        });
        assert_eq!(on_disk().accounts.len(), 41);

        // damaged at startup, with nothing in memory: the change is saved, the old file stays beside it
        fs::write(&path, "{ damaged").unwrap();
        *memory().write().unwrap() = None;
        set(|c| c.accounts.push(account("acc1".into())));
        assert_eq!(on_disk().accounts.len(), 1);
        assert_eq!(fs::read_to_string(path.with_extension("json.damaged")).unwrap(), "{ damaged");

        // reading never writes, also when there is an old command to replace
        let old = fs::read_to_string(&path).unwrap().replace("\"providers\": []", r#""providers": [{"id":"codex","name":"Codex","command":"codex exec --skip-git-repo-check --sandbox read-only --color never -"}]"#);
        fs::write(&path, &old).unwrap();
        assert_ne!(reload().providers[0].command, "codex exec --skip-git-repo-check --sandbox read-only --color never -");
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
    }
}
