#[macro_use]
mod i18n;
mod ai;
mod attachments;
mod cache;
mod calendar;
mod config;
mod daemon;
mod desktop;
mod export;
mod idle;
mod mail;
mod notify;
mod outbox;
mod oauth;
#[cfg(target_os = "linux")]
mod renderer;
mod sandbox;
#[cfg(target_os = "linux")]
mod tray;
mod smtp;
mod update;
#[cfg(test)]
mod e2e_test;

use attachments::{AttachState, AttachmentRef};
use config::{Account, AiProvider, AppConfig, AuthKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tauri::{webview::NewWindowResponse, AppHandle, DragDropEvent, Emitter, Manager, State, Url, WindowEvent};
use outbox::Outbox;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

type Res<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn imap(app: &AppHandle) -> State<'_, mail::ImapState> {
    app.state::<mail::ImapState>()
}

fn with_imap<T: Send + 'static>(
    app: AppHandle,
    account: String,
    f: impl Fn(&mut mail::Imap) -> Res<T> + Send + 'static,
) -> impl std::future::Future<Output = Res<T>> {
    blocking(move || imap(&app).with(&account, f))
}

/// Like `with_imap`, on the background connection (see `mail::ImapState`).
fn with_imap_bg<T: Send + 'static>(
    app: AppHandle,
    account: String,
    f: impl Fn(&mut mail::Imap) -> Res<T> + Send + 'static,
) -> impl std::future::Future<Output = Res<T>> {
    blocking(move || imap(&app).with_lane(&account, mail::Lane::Background, f))
}

// ---------- configuration ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicAccount {
    #[serde(flatten)]
    account: Account,
    /// password or token available
    has_secret: bool,
    /// secret in the configuration file because the keyring is missing
    secret_fallback: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicProvider {
    #[serde(flatten)]
    provider: AiProvider,
    /// a key is stored
    has_key: bool,
    /// key in the configuration file because the keyring is missing
    key_fallback: bool,
}

/// Configuration sent to the UI: without passwords, tokens or keys.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicConfig {
    accounts: Vec<PublicAccount>,
    providers: Vec<PublicProvider>,
    default_provider: Option<String>,
    ai_style: String,
    notifications: bool,
    /// bubblewrap usable to isolate AI CLIs
    sandbox_available: bool,
    /// linux | macos | windows
    platform: &'static str,
    /// built-in OAuth credentials available (one-click sign-in)
    oauth_clients: OAuthClients,
}

#[derive(Serialize)]
struct OAuthClients {
    google: bool,
    microsoft: bool,
}

#[tauri::command]
async fn get_config() -> Res<PublicConfig> {
    blocking(|| Ok(public_config())).await
}

fn public_config() -> PublicConfig {
        let cfg = config::load();
        PublicConfig {
            accounts: cfg
                .accounts
                .into_iter()
                .map(|a| PublicAccount {
                    has_secret: config::has_secret(&a),
                    secret_fallback: config::uses_fallback_password(&a),
                    account: Account { fallback_password: None, ..a },
                })
                .collect(),
            providers: cfg
                .providers
                .into_iter()
                .map(|p| PublicProvider {
                    has_key: !p.is_command() && config::ai_key(&p.id).is_some(),
                    key_fallback: cfg.ai_keys.contains_key(&p.id),
                    provider: p,
                })
                .collect(),
            default_provider: cfg.default_provider,
            ai_style: cfg.ai_style,
            notifications: cfg.notifications,
            sandbox_available: sandbox::available(),
            platform: std::env::consts::OS,
            oauth_clients: OAuthClients {
                google: oauth::app_client("google").is_some(),
                microsoft: oauth::app_client("microsoft").is_some(),
            },
        }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Boot {
    config: PublicConfig,
    /// folders from the cache, per account (missing = never synced)
    folders: HashMap<String, Vec<mail::Folder>>,
    /// first page of each account's Inbox, from the cache
    inbox: HashMap<String, mail::MessagePage>,
}

/// Startup in a single call: configuration, folders and the first page of the
/// Inbox from the cache. The list is drawn without waiting for 1 + 2N requests.
/// `limit`: page size with a single account; `unified_limit`: per account in
/// the unified mailbox.
#[tauri::command]
async fn bootstrap(app: AppHandle, limit: u32, unified_limit: u32) -> Res<Boot> {
    blocking(move || {
        let config = public_config();
        let cache = mail_cache(&app);
        let ids: Vec<String> = config.accounts.iter().filter(|a| a.has_secret).map(|a| a.account.id.clone()).collect();
        let per_account = if ids.len() == 1 { limit } else { unified_limit }.min(200);
        let mut folders = HashMap::new();
        let mut inbox = HashMap::new();
        for id in ids {
            let Some(list) = cache.folders(&id) else { continue };
            let path = list.iter().find(|f| f.role.as_deref() == Some("inbox")).map(|f| f.path.clone());
            if let Some(page) = path.and_then(|p| cache.page(&id, &p, 0, per_account)) {
                inbox.insert(id.clone(), tag(&id, page));
            }
            folders.insert(id, list);
        }
        daemon::emit_initial_health(&app);
        Ok(Boot { config, folders, inbox })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountInput {
    account: Account,
    /// `None` = keep the existing password (ignored for OAuth2)
    password: Option<String>,
    /// ticket of the sign-in done in the form (OAuth2 only)
    #[serde(default)]
    sign_in: Option<u64>,
}

fn normalized(mut a: Account) -> Res<Account> {
    a.fallback_password = None;
    if a.username.trim().is_empty() {
        a.username = a.email.clone();
    }
    if a.auth == AuthKind::Oauth2 {
        let o = a.oauth.as_ref().ok_or_else(|| tr!("OAuth configuration missing"))?;
        let mut n = oauth::normalize(o)?;
        if o.client_id.trim().is_empty() {
            // built-in credentials: do not copy them into the account
            n.client_id = String::new();
            n.client_secret = None;
        }
        a.oauth = Some(n);
    } else {
        a.oauth = None;
    }
    Ok(a)
}

/// Saved credentials (password, refresh/access token) can be used only
/// towards the same servers, with the same user and the same OAuth provider:
/// otherwise an IPC request could redirect them to a host chosen by whoever
/// sends it (AUD-012).
fn same_endpoint(a: &Account, b: &Account) -> bool {
    let host = |h: &str| h.trim().trim_end_matches('.').to_ascii_lowercase();
    host(&a.imap_host) == host(&b.imap_host)
        && host(&a.smtp_host) == host(&b.smtp_host)
        && a.imap_port == b.imap_port
        && a.smtp_port == b.smtp_port
        && a.username.trim() == b.username.trim()
        && a.auth == b.auth
        && a.oauth.as_ref().map(|o| (&o.token_url, &o.client_id)) == b.oauth.as_ref().map(|o| (&o.token_url, &o.client_id))
}

fn missing_secret(kind: &AuthKind) -> String {
    match kind {
        AuthKind::Password => tr!("Enter the password (server or user changed)"),
        AuthKind::Oauth2 => tr!("Press “Sign in” to authorize the account"),
    }
}

#[tauri::command]
async fn test_account(input: AccountInput) -> Res<String> {
    blocking(move || {
        let mut account = normalized(input.account)?;
        let fresh = input.password.filter(|p| !p.is_empty() && account.auth == AuthKind::Password);
        let ticket = input.sign_in.filter(|_| account.auth == AuthKind::Oauth2);
        let creds = match (fresh, ticket) {
            (Some(p), _) => mail::Creds::Password(p),
            (None, Some(t)) => mail::Creds::Bearer(oauth::pending_token(&account.id, t)?),
            (None, None) => {
                // saved credentials: only towards the same servers
                let cfg = config::load();
                let saved = cfg.account(&account.id).map_err(|_| missing_secret(&account.auth))?;
                if !same_endpoint(saved, &account) {
                    return Err(missing_secret(&account.auth));
                }
                account.fallback_password = saved.fallback_password.clone();
                mail::creds_for(&account)?
            }
        };
        let mut s = mail::connect(&account, &creds)?;
        let n = s.list(Some(""), Some("*")).map(|l| l.len()).unwrap_or(0);
        let _ = s.logout();
        Ok(tr!("Connection successful · {0} folders", n))
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedAccount {
    id: String,
    in_keyring: bool,
}

/// The secret the form brings: a password typed, or the token of its sign-in.
fn fresh_secret(password: Option<String>, sign_in: Option<u64>, account: &Account) -> Res<Option<String>> {
    match account.auth {
        AuthKind::Password => Ok(password.filter(|p| !p.is_empty())),
        AuthKind::Oauth2 => sign_in
            .map(|t| oauth::pending_refresh(&account.id, t).ok_or_else(|| missing_secret(&account.auth)))
            .transpose(),
    }
}

/// The new secret, or the existing one — the latter only if server, user and
/// provider do not change (AUD-012).
fn secret_to_save(fresh: Option<String>, prev: Option<&Account>, account: &Account) -> Res<String> {
    match (fresh, prev) {
        (Some(s), _) => Ok(s),
        (None, Some(p)) if same_endpoint(p, account) => config::secret_for(p).map_err(|_| missing_secret(&account.auth)),
        (None, _) => Err(missing_secret(&account.auth)),
    }
}

/// What the keyring held for the account before a save.
enum Before {
    Secret(String),
    /// new account, or its secret was in the file
    Nothing,
    /// there, but not readable now
    Unknown,
}

/// Stores the secret, then lets `save` write the configuration (with the secret,
/// if the keyring did not take it). The sign-in `draft_id` ends only once saved:
/// otherwise the keyring goes back to how it was and Save can be retried.
fn store_and_save(
    draft_id: &str,
    secret: String,
    before: Before,
    store: impl Fn(&str) -> bool,
    delete: impl FnOnce(),
    save: impl FnOnce(Option<String>) -> Res<()>,
) -> Res<bool> {
    let in_keyring = store(&secret);
    if let Err(e) = save((!in_keyring).then_some(secret)) {
        match before {
            Before::Secret(old) if in_keyring => {
                store(&old);
            }
            Before::Nothing if in_keyring => delete(),
            _ => {}
        }
        return Err(e);
    }
    oauth::forget(draft_id);
    Ok(in_keyring)
}

/// Writes secret and configuration; also says whether server or user changed.
fn write_account(mut account: Account, fresh: Option<String>) -> Res<(SavedAccount, bool)> {
    // from disk: the daemon may have rotated a refresh token kept in the file
    let cfg = config::reload();
    let draft_id = account.id.clone();
    let prev = cfg.accounts.iter().find(|a| a.id == account.id && !a.id.is_empty()).cloned();
    if prev.is_none() {
        account.id = config::new_account_id(&cfg.accounts);
    }
    let moved = prev.as_ref().is_some_and(|p| !same_endpoint(p, &account));
    let secret = secret_to_save(fresh, prev.as_ref(), &account)?;
    let before = match prev.as_ref().filter(|p| p.fallback_password.is_none()) {
        Some(p) => config::secret_for(p).map_or(Before::Unknown, Before::Secret),
        None => Before::Nothing,
    };
    let (id, written) = (account.id.clone(), account.clone());
    let in_keyring = store_and_save(
        &draft_id,
        secret,
        before,
        |s| config::store_secret(&id, s),
        || config::delete_secret(&written),
        |fallback| {
            account.fallback_password = fallback;
            config::update(|cfg| {
                match cfg.accounts.iter_mut().find(|a| a.id == account.id) {
                    Some(a) => *a = account.clone(),
                    None => cfg.accounts.push(account.clone()),
                }
                Ok(())
            })
        },
    )?;
    oauth::invalidate(&account.id);
    calendar::forget(&account.id);
    Ok((SavedAccount { id: account.id, in_keyring }, moved))
}

/// Accounts are added, changed and removed one at a time, and not while the
/// access of that account is being renewed.
fn changing_account<T>(id: &str, f: impl FnOnce() -> T) -> T {
    static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CHANGING.lock().unwrap_or_else(|p| p.into_inner());
    if config::load().account(id).is_ok_and(|a| a.auth == AuthKind::Oauth2) { oauth::exclusive(id, f) } else { f() }
}

/// `None` if there was no such account.
fn remove_account(id: &str) -> Res<Option<Account>> {
    changing_account(id, || {
        let removed = config::update(|cfg| {
            let i = cfg.accounts.iter().position(|a| a.id == id);
            Ok(i.map(|i| cfg.accounts.remove(i)))
        })?;
        if let Some(a) = &removed {
            config::delete_secret(a);
            oauth::forget(&a.id);
            calendar::forget(&a.id);
        }
        Ok(removed)
    })
}

#[tauri::command]
async fn save_account(app: AppHandle, input: AccountInput) -> Res<SavedAccount> {
    let saved = blocking(move || {
        let account = normalized(input.account)?;
        // read before the locks, and left pending until the account is written
        let fresh = fresh_secret(input.password, input.sign_in, &account)?;
        changing_account(&account.id.clone(), || write_account(account, fresh))
    })
    .await?;
    let (saved, moved) = saved;
    if moved {
        // another server or another user: the cache is no longer valid
        let (app2, id) = (app.clone(), saved.id.clone());
        blocking(move || {
            mail_cache(&app2).purge_account(&id);
            Ok(())
        })
        .await?;
    }
    imap(&app).reset(&saved.id);
    let (app2, id) = (app.clone(), saved.id.clone());
    let _ = blocking(move || {
        daemon::restart_account(&app2, &id);
        Ok(())
    })
    .await;
    Ok(saved)
}

#[tauri::command]
async fn delete_account(app: AppHandle, id: String) -> Res<()> {
    let id2 = id.clone();
    blocking(move || remove_account(&id2)).await?;
    let (app2, id2) = (app.clone(), id.clone());
    blocking(move || {
        mail_cache(&app2).purge_account(&id2);
        Ok(())
    })
    .await?;
    imap(&app).reset(&id);
    let app2 = app.clone();
    let _ = blocking(move || {
        daemon::sync_or_reload(&app2);
        Ok(())
    })
    .await;
    Ok(())
}

/// OAuth2 sign-in in the system browser; the token stays pending until the
/// account is saved.
#[tauri::command]
async fn oauth_connect(account: Account) -> Res<u64> {
    blocking(move || {
        let settings = account.oauth.clone().ok_or_else(|| tr!("OAuth configuration missing"))?;
        oauth::authorize(&account.id, &settings, account.email.trim(), desktop::open_url)
    })
    .await
}

/// Imports the Google credentials JSON chosen with the native dialog: the
/// webview passes no paths.
#[tauri::command]
async fn oauth_import_google(app: AppHandle) -> Res<bool> {
    let app2 = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app2.dialog()
            .file()
            .set_title(i18n::t("Google OAuth credentials (client_secret_….json)"))
            .add_filter("JSON", &["json"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked.and_then(|f| f.into_path().ok()) else { return Ok(false) };
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return Err(tr!("Invalid file"));
    }
    let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    oauth::import_google_client(&json)?;
    let _ = blocking(move || {
        daemon::sync_or_reload(&app);
        Ok(())
    })
    .await;
    Ok(true)
}

#[tauri::command]
async fn oauth_set_microsoft(app: AppHandle, client_id: String) -> Res<()> {
    blocking(move || {
        oauth::set_microsoft_client(&client_id)?;
        daemon::sync_or_reload(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
fn oauth_cancel() {
    oauth::cancel();
}

/// The form that signed in was left without saving.
#[tauri::command]
fn oauth_discard(account_id: String, sign_in: u64) {
    oauth::discard(&account_id, sign_in);
}

#[tauri::command]
async fn save_preferences(app: AppHandle, notifications: bool, alerts: bool) -> Res<()> {
    blocking(move || {
        config::update(|cfg| {
            cfg.notifications = notifications;
            cfg.alerts = alerts;
            Ok(())
        })?;
        daemon::sync_or_reload(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn daemon_status() -> Res<daemon::DaemonStatus> {
    blocking(|| Ok(daemon::status())).await
}

#[tauri::command]
async fn daemon_set_enabled(app: AppHandle, enabled: bool) -> Res<daemon::DaemonStatus> {
    let st = blocking(move || daemon::set_enabled(enabled)).await?;
    let _ = app.emit("daemon://status", st.clone());
    Ok(st)
}

#[tauri::command]
async fn daemon_set_paused(paused: bool) -> Res<daemon::DaemonStatus> {
    blocking(move || daemon::set_paused(paused)).await
}

/// Closes the window; `daemon`: and stops the background mail, as chosen in the tray.
#[tauri::command]
async fn quit(app: AppHandle, daemon: bool) -> Res<()> {
    if daemon {
        blocking(|| {
            daemon::quit();
            Ok(())
        })
        .await?;
    }
    app.exit(0);
    Ok(())
}

/// `--show=<target>`: what the window opens on (from the tray or a notification). The page knows the
/// targets (src/lib/tray.ts); here only their characters are checked.
fn show_argument(args: impl Iterator<Item = String>) -> String {
    let safe = |s: &String| s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || ":-_".contains(c));
    args.filter_map(|a| a.strip_prefix("--show=").map(str::to_string)).find(safe).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiSettings {
    providers: Vec<AiProvider>,
    default_provider: Option<String>,
    ai_style: String,
    /// keys typed now, by provider; empty = forget the stored one
    #[serde(default)]
    keys: HashMap<String, String>,
}

/// Every new command, or one with reduced isolation, and every new service the
/// emails would go to, must be confirmed in a NATIVE dialog: even a
/// hypothetical XSS in the webview could not click it (AUD-007).
#[tauri::command]
async fn save_ai_settings(app: AppHandle, settings: AiSettings) -> Res<()> {
    blocking(move || {
        let new = tidy_providers(settings.providers, &settings.keys)?;
        let old = config::load().providers;
        let ask = |title: &'static str, text: String| {
            app.dialog()
                .message(text)
                .title(i18n::t(title))
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom(tr!("Allow"), tr!("Cancel")))
                .blocking_show()
        };
        let commands = ai_changes_needing_approval(&old, &new);
        if !commands.is_empty()
            && !ask("Allow a new AI command?", tr!(
                "For AI features Yatagarasu will run on your computer:\n\n{0}\n\nThe text of your emails will be passed to this program. Allow only commands you trust.",
                commands.join("\n")
            ))
        {
            return Err(tr!("Change cancelled"));
        }
        let services = ai_services_needing_approval(&old, &new);
        if !services.is_empty()
            && !ask("Allow a new AI service?", tr!(
                "For AI features Yatagarasu will send over the network to:\n\n{0}\n\nThis service will receive the text of the emails you use the assistant on. Allow only services you trust.",
                services.join("\n")
            ))
        {
            return Err(tr!("Change cancelled"));
        }
        // on what is saved now: the questions may have been open for a while.
        // The keys go to the keyring first: it may ask to be unlocked, and the file must not wait
        static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = CHANGING.lock().unwrap_or_else(|p| p.into_inner());
        let mut ai = config::load();
        apply_ai_settings(&mut ai, new, &settings.keys);
        config::update(|cfg| {
            cfg.providers = ai.providers;
            cfg.ai_keys = ai.ai_keys;
            cfg.default_provider = settings.default_provider;
            cfg.ai_style = settings.ai_style;
            Ok(())
        })
    })
    .await
}

/// Checks what the interface sent, and keeps for each provider only the fields of its kind.
fn tidy_providers(providers: Vec<AiProvider>, keys: &HashMap<String, String>) -> Res<Vec<AiProvider>> {
    let mut seen = HashSet::new();
    providers
        .into_iter()
        .map(|p| {
            if p.id.is_empty() || !seen.insert(p.id.clone()) {
                return Err(tr!("Two providers have the same identifier"));
            }
            if p.is_command() {
                return Ok(AiProvider { endpoint: String::new(), model: String::new(), ..p });
            }
            if let Some(key) = keys.get(&p.id) {
                ai::api::check_key(&p.kind, key.trim())?;
            }
            Ok(AiProvider { endpoint: p.endpoint.trim().into(), model: p.model.trim().into(), command: String::new(), sandbox: true, allow: vec![], ..p })
        })
        .collect()
}

/// Puts the providers in the configuration and their keys in the keyring. A
/// stored key is bound to the service it was typed for: a provider that is
/// gone, or that points elsewhere, loses it (as for the passwords of the accounts).
fn apply_ai_settings(cfg: &mut AppConfig, new: Vec<AiProvider>, keys: &HashMap<String, String>) {
    for old in std::mem::take(&mut cfg.providers).iter().filter(|p| !p.is_command()) {
        let same = new.iter().any(|p| p.id == old.id && p.kind == old.kind && ai::api::destination(p) == ai::api::destination(old));
        if !same {
            cfg.delete_ai_key(&old.id);
        }
    }
    for p in new.iter().filter(|p| !p.is_command()) {
        match keys.get(&p.id).map(|k| k.trim()) {
            Some("") => cfg.delete_ai_key(&p.id),
            Some(key) => cfg.set_ai_key(&p.id, key),
            None => {}
        }
    }
    cfg.providers = new;
}

/// Services the emails did not go to until now.
fn ai_services_needing_approval(old: &[AiProvider], new: &[AiProvider]) -> Vec<String> {
    let known: HashSet<_> = old.iter().filter_map(ai::api::destination).collect();
    let mut seen = HashSet::new();
    new.iter()
        .filter_map(ai::api::destination)
        .filter(|d| !known.contains(d) && seen.insert(d.clone()))
        .map(|(name, address)| format!("  {name}\n    {address}"))
        .collect()
}

/// New commands and relaxed isolation (turned off or folders added): these
/// are privilege escalations and require confirmation.
fn ai_changes_needing_approval(old: &[AiProvider], new: &[AiProvider]) -> Vec<String> {
    let mut seen = HashSet::new();
    new.iter()
        .filter(|p| p.is_command() && !p.command.trim().is_empty())
        .filter_map(|p| {
            let cmd = p.command.trim();
            let prev: Vec<&AiProvider> = old.iter().filter(|o| o.command.trim() == cmd).collect();
            let line = if prev.is_empty() {
                format!("  {cmd}{}", if p.sandbox { String::new() } else { format!("\n    ⚠ {}", i18n::t("without isolation")) })
            } else if !p.sandbox && prev.iter().all(|o| o.sandbox) {
                format!("  {cmd}\n    ⚠ {}", i18n::t("isolation turned off: it will be able to read all your files"))
            } else {
                let new_paths: Vec<&str> = p
                    .allow
                    .iter()
                    .map(|a| a.trim())
                    .filter(|a| !a.is_empty() && prev.iter().all(|o| !o.allow.iter().any(|x| x.trim() == *a)))
                    .collect();
                if new_paths.is_empty() || !p.sandbox {
                    return None;
                }
                format!("  {cmd}\n    {} {}", i18n::t("access to:"), new_paths.join(", "))
            };
            seen.insert(line.clone()).then_some(line)
        })
        .collect()
}

// ---------- mail ----------

fn tag(account: &str, mut page: mail::MessagePage) -> mail::MessagePage {
    for m in page.messages.iter_mut() {
        m.account = account.to_string();
    }
    page
}

fn mail_cache(app: &AppHandle) -> State<'_, cache::Cache> {
    app.state::<cache::Cache>()
}

/// Folders saved in the cache, to show immediately (`None` = never synced).
#[tauri::command]
async fn cached_folders(app: AppHandle, account: String) -> Res<Option<Vec<mail::Folder>>> {
    blocking(move || Ok(mail_cache(&app).folders(&account))).await
}

#[tauri::command]
async fn list_folders(app: AppHandle, account: String) -> Res<Vec<mail::Folder>> {
    blocking(move || {
        let folders = imap(&app).with_lane(&account, mail::Lane::Background, mail::list_folders)?;
        mail_cache(&app).set_folders(&account, &folders);
        Ok(folders)
    })
    .await
}

// ---------- calendar ----------

/// Calendars of every account (`force`: redo the discovery on the server).
#[tauri::command]
async fn calendar_list(force: bool) -> Res<calendar::CalendarList> {
    blocking(move || Ok(calendar::list(force))).await
}

/// Events (occurrences already expanded) between two instants in milliseconds.
#[tauri::command]
async fn calendar_events(from: i64, to: i64) -> Res<calendar::EventList> {
    blocking(move || Ok(calendar::events(from, to))).await
}

#[tauri::command]
async fn calendar_create(account: String, calendar: String, draft: calendar::EventDraft) -> Res<()> {
    blocking(move || calendar::create(&account, &calendar, &draft)).await
}

#[tauri::command]
async fn calendar_update(
    account: String,
    href: String,
    etag: Option<String>,
    occurrence: Option<i64>,
    draft: calendar::EventDraft,
) -> Res<()> {
    blocking(move || calendar::update(&account, &href, etag.as_deref(), occurrence, &draft)).await
}

/// Deletes an event; with `occurrence` only that occurrence of the series.
#[tauri::command]
async fn calendar_delete(account: String, href: String, etag: Option<String>, occurrence: Option<i64>) -> Res<()> {
    blocking(move || calendar::delete(&account, &href, etag.as_deref(), occurrence)).await
}

/// Guarantees an Archive folder (creates it if missing) and returns the folders.
#[tauri::command]
async fn ensure_archive(app: AppHandle, account: String) -> Res<Vec<mail::Folder>> {
    blocking(move || {
        let folders = imap(&app).with(&account, mail::ensure_archive)?;
        mail_cache(&app).set_folders(&account, &folders);
        Ok(folders)
    })
    .await
}

/// Unread count of a single folder: after an IDLE event this is enough, not
/// the whole folder tree.
#[tauri::command]
async fn folder_unread(app: AppHandle, account: String, path: String) -> Res<u32> {
    blocking(move || {
        let n = imap(&app).with_lane(&account, mail::Lane::Background, |s| mail::folder_unread(s, &path))?;
        mail_cache(&app).set_folder_unread(&account, &path, n);
        Ok(n)
    })
    .await
}

/// Special folders known from the cache (they avoid a LIST on every operation).
fn roles(app: &AppHandle, account: &str) -> mail::Roles {
    mail_cache(app).folders(account).map(|f| mail::Roles::from_folders(&f)).unwrap_or_default()
}

/// Page of messages from the cache, to show immediately (`None` = folder never synced).
#[tauri::command]
async fn cached_messages(app: AppHandle, account: String, folder: String, offset: u32, limit: u32) -> Res<Option<mail::MessagePage>> {
    let id = account.clone();
    let page = blocking(move || Ok(mail_cache(&app).page(&account, &folder, offset, limit))).await?;
    Ok(page.map(|p| tag(&id, p)))
}

/// Prefetches in progress, so as not to start two on the same folder.
#[derive(Default)]
struct Prefetching(std::sync::Mutex<HashSet<(String, String)>>);

/// Prefetches in the background (dedicated connection) the recent messages of
/// the page just synced, so opening them is instant.
fn schedule_prefetch(app: &AppHandle, account: &str, folder: &str, page: &mail::MessagePage) {
    let key = (account.to_string(), folder.to_string());
    if !app.state::<Prefetching>().0.lock().unwrap().insert(key.clone()) {
        return;
    }
    let candidates: Vec<u32> = page
        .messages
        .iter()
        .filter(|m| m.size <= mail::PREFETCH_MAX_SIZE)
        .take(40)
        .map(|m| m.uid)
        .collect();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (account, folder) = &key;
        let cache = mail_cache(&app);
        let todo = cache.missing_bodies(account, folder, &candidates);
        if !todo.is_empty() {
            // one session, one EXAMINE, then the connection closes: it does not
            // stay open for hours doing nothing
            let st = imap(&app);
            let _ = st.with_lane(account, mail::Lane::Prefetch, |s| mail::prefetch(s, &cache, account, folder, &todo));
            st.close_lane(account, mail::Lane::Prefetch);
        }
        app.state::<Prefetching>().0.lock().unwrap().remove(&key);
    });
}

#[tauri::command]
async fn list_messages(
    app: AppHandle,
    account: String,
    folder: String,
    offset: u32,
    limit: u32,
    background: Option<bool>,
) -> Res<mail::MessagePage> {
    let id = account.clone();
    let path = folder.clone();
    let app2 = app.clone();
    let run = move |s: &mut mail::Imap| mail::sync_page(s, &mail_cache(&app2), &id, &folder, offset, limit);
    let page = if background.unwrap_or(false) {
        with_imap_bg(app.clone(), account.clone(), run).await?
    } else {
        with_imap(app.clone(), account.clone(), run).await?
    };
    if offset == 0 {
        schedule_prefetch(&app, &account, &path, &page);
    }
    Ok(tag(&account, page))
}

/// Server search (also in the message text and in messages never downloaded),
/// on the background connection: meanwhile the UI shows the local results.
#[tauri::command]
async fn search_messages(app: AppHandle, account: String, folder: String, query: String) -> Res<mail::MessagePage> {
    let id = account.clone();
    let page = blocking(move || {
        let cache = mail_cache(&app);
        imap(&app).with_lane(&account, mail::Lane::Background, |s| mail::search(s, &cache, &account, &folder, &query))
    })
    .await?;
    Ok(tag(&id, page))
}

/// Instant search in the local cache (FTS5 index), without network.
#[tauri::command]
async fn search_local(app: AppHandle, account: String, folder: String, query: String) -> Res<mail::MessagePage> {
    let id = account.clone();
    let messages = blocking(move || Ok(mail_cache(&app).search(&account, &folder, &query, 100))).await?;
    Ok(tag(&id, mail::MessagePage { total: messages.len() as u32, messages }))
}

/// Conversation from the cache (all synced folders), without network.
#[tauri::command]
async fn cached_thread(app: AppHandle, account: String, ids: Vec<String>) -> Res<Vec<mail::MessageSummary>> {
    let id = account.clone();
    let list = blocking(move || Ok(mail_cache(&app).thread(&account, &ids))).await?;
    Ok(tag(&id, mail::MessagePage { total: 0, messages: list }).messages)
}

// ---------- AI triage ----------

/// Triage categories (`src/lib/triage.ts`). Entries saved before 0.3.1 have Italian ids, mapped by the UI when read.
const TRIAGE_CATEGORIES: [&str; 7] = ["important", "action", "personal", "work", "notification", "newsletter", "promotion"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TriageKey {
    account: String,
    message_id: String,
}

/// Saved triage of the given messages (those in the list).
#[tauri::command]
async fn triage_get(app: AppHandle, keys: Vec<TriageKey>) -> Res<Vec<cache::TriageEntry>> {
    if keys.len() > 5000 {
        return Err(tr!("Too many entries"));
    }
    let keys: Vec<(String, String)> = keys.into_iter().map(|k| (k.account, k.message_id)).collect();
    blocking(move || Ok(mail_cache(&app).triage(&keys))).await
}

#[tauri::command]
async fn triage_put(app: AppHandle, entries: Vec<cache::TriageEntry>) -> Res<()> {
    if entries.len() > 5000 {
        return Err(tr!("Too many entries"));
    }
    let entries: Vec<cache::TriageEntry> = entries
        .into_iter()
        .filter(|e| TRIAGE_CATEGORIES.contains(&e.cat.as_str()) && !e.message_id.is_empty() && e.message_id.len() <= 998)
        .map(|e| cache::TriageEntry { why: e.why.chars().take(200).collect(), ..e })
        .collect();
    blocking(move || {
        mail_cache(&app).put_triage(&entries);
        Ok(())
    })
    .await
}

/// Last opened messages, already parsed (with inline images): going back and
/// forth with j/k does not redo the MIME parsing. Cap on count and bytes.
#[derive(Default)]
struct OpenMessages(std::sync::Mutex<std::collections::VecDeque<(MsgKey, std::sync::Arc<Parsed>)>>);

type MsgKey = (String, String, u32);

struct Parsed {
    msg: mail::FullMessage,
    inline: Vec<mail::InlineData>,
    bytes: usize,
}

const OPEN_MAX: usize = 8;
const OPEN_MAX_BYTES: usize = 24 << 20;

impl OpenMessages {
    fn get(&self, key: &MsgKey) -> Option<std::sync::Arc<Parsed>> {
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let i = q.iter().position(|(k, _)| k == key)?;
        let item = q.remove(i)?;
        let v = item.1.clone();
        q.push_front(item);
        Some(v)
    }

    fn put(&self, key: MsgKey, p: Parsed) -> std::sync::Arc<Parsed> {
        let p = std::sync::Arc::new(p);
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        q.retain(|(k, _)| k != &key);
        q.push_front((key, p.clone()));
        while q.len() > OPEN_MAX || (q.len() > 1 && q.iter().map(|(_, v)| v.bytes).sum::<usize>() > OPEN_MAX_BYTES) {
            q.pop_back();
        }
        p
    }

    fn forget(&self, account: &str, folder: &str, uid: u32) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).retain(|(k, _)| !(k.0 == account && k.1 == folder && k.2 == uid));
    }
}

/// Parsed message: from memory, from the disk cache or from the server (and
/// then into the cache). Also returns whether it was already read.
fn open_message(app: &AppHandle, account: &str, folder: &str, uid: u32) -> Res<(std::sync::Arc<Parsed>, bool)> {
    let key: MsgKey = (account.to_string(), folder.to_string(), uid);
    let cache = mail_cache(app);
    if let Some(p) = app.state::<OpenMessages>().get(&key) {
        let seen = cache.summary(account, folder, uid).is_some_and(|s| s.seen);
        return Ok((p, seen));
    }
    let (raw, seen, flagged, draft) = match cache.body_with_flags(account, folder, uid) {
        Some(hit) => hit,
        None => {
            let seen = cache.summary(account, folder, uid).is_some_and(|s| s.seen);
            let (raw, flagged, draft) = imap(app).with(account, |s| mail::download(s, folder, uid))?;
            cache.put_body(account, folder, uid, &raw);
            (raw, seen, flagged, draft)
        }
    };
    let (msg, inline) = mail::parse_full_with_inline(&raw, folder, uid, flagged, draft)?;
    let bytes = raw.len() / 2 + msg.text.len() + msg.html.as_ref().map_or(0, String::len) + inline.iter().map(|i| i.bytes.len()).sum::<usize>();
    Ok((app.state::<OpenMessages>().put(key, Parsed { msg, inline, bytes }), seen))
}

#[tauri::command]
async fn get_message(app: AppHandle, account: String, folder: String, uid: u32, peek: Option<bool>) -> Res<mail::FullMessage> {
    let (acc, path, app2) = (account.clone(), folder.clone(), app.clone());
    let (mut m, seen) = blocking(move || {
        let (p, seen) = open_message(&app2, &acc, &path, uid)?;
        let mut m = p.msg.clone();
        // flags may have changed after the previous open
        if let Some(s) = mail_cache(&app2).summary(&acc, &path, uid) {
            m.flagged = s.flagged;
        }
        Ok((m, seen))
    })
    .await?;
    m.account = account.clone();
    // peek: read for an export, without marking it as read
    if !seen && !peek.unwrap_or(false) {
        // mark as read without making the open wait
        let app3 = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if imap(&app3).with_lane(&account, mail::Lane::Background, |s| mail::set_flag(s, &folder, uid, "seen", true)).is_ok() {
                mail_cache(&app3).set_flag(&account, &folder, uid, "seen", true);
            }
        });
    }
    Ok(m)
}

/// Bytes of an inline image (`cid:`), as an ArrayBuffer: no Base64 in the JSON
/// nor `atob()` in the webview. Only the parts listed by `get_message` (same
/// caps on count and size, AUD-002).
#[tauri::command]
async fn inline_part(app: AppHandle, account: String, folder: String, uid: u32, cid: String) -> Res<tauri::ipc::Response> {
    blocking(move || {
        let (p, _) = open_message(&app, &account, &folder, uid)?;
        let part = p.inline.iter().find(|i| i.cid == cid).ok_or_else(|| tr!("Image not found"))?;
        Ok(tauri::ipc::Response::new(part.bytes.clone()))
    })
    .await
}

#[tauri::command]
async fn thread_messages(
    app: AppHandle,
    account: String,
    folder: String,
    uid: Option<u32>,
    ids: Vec<String>,
) -> Res<Vec<mail::MessageSummary>> {
    let id = account.clone();
    let mut list = blocking(move || {
        let roles = roles(&app, &account);
        let cache = mail_cache(&app);
        imap(&app).with_lane(&account, mail::Lane::Background, |s| {
            let ctx = mail::ThreadCtx { roles: &roles, cache: &cache, account: &account };
            mail::thread(s, &ctx, &folder, uid, &ids)
        })
    })
    .await?;
    for m in list.iter_mut() {
        m.account = id.clone();
    }
    Ok(list)
}

#[tauri::command]
async fn set_flag(app: AppHandle, account: String, folder: String, uid: u32, flag: String, on: bool) -> Res<()> {
    blocking(move || {
        imap(&app).with(&account, |s| mail::set_flag(s, &folder, uid, &flag, on))?;
        mail_cache(&app).set_flag(&account, &folder, uid, &flag, on);
        Ok(())
    })
    .await
}

/// Most messages in one bulk action (multi-selection), so that a page cannot
/// queue unbounded IMAP work.
const MAX_BULK: usize = 10_000;

fn bulk(uids: &[u32]) -> Res<()> {
    if uids.len() > MAX_BULK {
        return Err(tr!("Too many messages selected (at most {0})", MAX_BULK));
    }
    Ok(())
}

/// Flag on several messages of one folder (multi-selection).
#[tauri::command]
async fn set_flags(app: AppHandle, account: String, folder: String, uids: Vec<u32>, flag: String, on: bool) -> Res<()> {
    bulk(&uids)?;
    blocking(move || {
        imap(&app).with(&account, |s| mail::set_flags(s, &folder, &uids, &flag, on))?;
        let cache = mail_cache(&app);
        for &uid in &uids {
            cache.set_flag(&account, &folder, uid, &flag, on);
        }
        Ok(())
    })
    .await
}

/// Moves several messages of one folder (multi-selection).
#[tauri::command]
async fn move_messages(app: AppHandle, account: String, folder: String, uids: Vec<u32>, target: String) -> Res<()> {
    bulk(&uids)?;
    blocking(move || {
        imap(&app).with(&account, |s| mail::move_messages(s, &folder, &uids, &target))?;
        let cache = mail_cache(&app);
        let open = app.state::<OpenMessages>();
        for &uid in &uids {
            cache.remove(&account, &folder, uid);
            open.forget(&account, &folder, uid);
        }
        Ok(())
    })
    .await
}

/// "Undo" can put back at most as many: each one is a search on the server.
const MAX_UNDO: usize = 100;

/// Puts back messages just moved from `target` into `folder`; returns how many were found.
#[tauri::command]
async fn undo_move(app: AppHandle, account: String, folder: String, target: String, ids: Vec<String>) -> Res<usize> {
    if ids.len() > MAX_UNDO {
        return Err(tr!("Too many messages selected (at most {0})", MAX_UNDO));
    }
    blocking(move || {
        let roles = roles(&app, &account);
        let (gone, found) = imap(&app).with(&account, |s| mail::undo_move(s, &target, &folder, &ids, &roles))?;
        let cache = mail_cache(&app);
        let open = app.state::<OpenMessages>();
        for uid in gone {
            cache.remove(&account, &target, uid);
            open.forget(&account, &target, uid);
        }
        Ok(found)
    })
    .await
}

/// "Mark all as read" from the folder menu.
#[tauri::command]
async fn mark_folder_read(app: AppHandle, account: String, folder: String) -> Res<()> {
    blocking(move || {
        imap(&app).with(&account, |s| mail::mark_all_read(s, &folder))?;
        mail_cache(&app).mark_all_read(&account, &folder);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn move_message(app: AppHandle, account: String, folder: String, uid: u32, target: String) -> Res<()> {
    blocking(move || {
        imap(&app).with(&account, |s| mail::move_message(s, &folder, uid, &target))?;
        mail_cache(&app).remove(&account, &folder, uid);
        app.state::<OpenMessages>().forget(&account, &folder, uid);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn delete_message(app: AppHandle, account: String, folder: String, uid: u32) -> Res<()> {
    blocking(move || {
        imap(&app).with(&account, |s| mail::delete_uid(s, &folder, uid))?;
        mail_cache(&app).remove(&account, &folder, uid);
        app.state::<OpenMessages>().forget(&account, &folder, uid);
        Ok(())
    })
    .await
}

/// Saves the attachment in ~/Downloads and shows it in the file manager.
#[tauri::command]
async fn save_attachment(app: AppHandle, account: String, folder: String, uid: u32, index: u32) -> Res<String> {
    blocking(move || {
        let raw = raw_message(&app, &account, &folder, uid)?;
        let path = mail::save_attachment(&raw, index)?;
        let _ = desktop::reveal(&path);
        Ok(path.to_string_lossy().into_owned())
    })
    .await
}

/// Whole message: from the cache (0 bytes of network) or from the server, saving it.
fn raw_message(app: &AppHandle, account: &str, folder: &str, uid: u32) -> Res<Vec<u8>> {
    let cache = mail_cache(app);
    if let Some(raw) = cache.body(account, folder, uid) {
        return Ok(raw);
    }
    let (raw, _, _) = imap(app).with(account, |s| mail::download(s, folder, uid))?;
    cache.put_body(account, folder, uid, &raw);
    Ok(raw)
}

#[tauri::command]
fn open_link(url: String) -> Res<()> {
    desktop::open_url(&url)
}

// ---------- outgoing attachments ----------

#[tauri::command]
async fn pick_attachments(app: AppHandle) -> Res<Vec<AttachmentRef>> {
    let app2 = app.clone();
    let files = tokio::task::spawn_blocking(move || app2.dialog().file().set_title(i18n::t("Attach files")).blocking_pick_files())
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let paths = files.into_iter().filter_map(|f| f.into_path().ok());
    Ok(app.state::<AttachState>().add_files(paths))
}

/// Registers the attachments of an existing message (forward, reopened draft).
#[tauri::command]
async fn message_attachments(app: AppHandle, account: String, folder: String, uid: u32) -> Res<Vec<AttachmentRef>> {
    blocking(move || {
        let parts = mail::attachment_parts(&raw_message(&app, &account, &folder, uid)?)?;
        let st = app.state::<AttachState>();
        Ok(parts.into_iter().map(|(name, mime, data)| st.add_bytes(&name, &mime, data)).collect())
    })
    .await
}

#[tauri::command]
fn remove_attachment(state: State<'_, AttachState>, token: String) {
    state.remove(&token);
}

// ---------- sending and drafts ----------

fn deliver(app: &AppHandle, message: &smtp::Outgoing) -> Res<()> {
    let account = config::load().account(&message.account)?.clone();
    let files = app.state::<AttachState>().resolve(&message.attachments)?;
    let id = smtp::new_message_id(&account);
    let email = smtp::build(&account, message, files, &id, false)?;
    // the RFC 5322 copy is needed only if we have to put it in "Sent" ourselves
    let keep_raw = !smtp::server_saves_sent(&account);
    let raw = smtp::send(&account, &mail::creds_for(&account)?, &email, keep_raw)?;
    drop(email);
    // from here on the message has left: the errors below do not undo it
    let st = app.state::<AttachState>();
    message.attachments.iter().for_each(|t| st.remove(t));
    let state = imap(app);
    if let Some(raw) = raw {
        let known = roles(app, &account.id);
        let _ = state.with_lane(&account.id, mail::Lane::Background, |s| mail::append_sent(s, &raw, &known));
    }
    if let (Some(uid), Some(folder)) = (message.draft_uid, message.draft_folder.as_deref()) {
        let _ = state.with(&account.id, |s| mail::delete_uid(s, folder, uid));
    }
    Ok(())
}

#[tauri::command]
async fn send_message(app: AppHandle, message: smtp::Outgoing) -> Res<()> {
    blocking(move || deliver(&app, &message)).await
}

/// "Undo send": the page counts the seconds, the message waits in `Outbox`.
#[tauri::command]
async fn hold_message(app: AppHandle, message: smtp::Outgoing) -> Res<()> {
    blocking(move || {
        // what is wrong with it (an address, a missing file) is said now, with the message still open
        let account = config::load().account(&message.account)?.clone();
        let files = app.state::<AttachState>().resolve(&message.attachments)?;
        smtp::build(&account, &message, files, &smtp::new_message_id(&account), false)?;
        app.state::<Outbox<smtp::Outgoing>>().hold(message)
    })
    .await
}

#[tauri::command]
async fn release_message(app: AppHandle) -> Res<()> {
    blocking(move || app.state::<Outbox<smtp::Outgoing>>().release(|m| deliver(&app, m)).unwrap_or(Ok(()))).await
}

#[tauri::command]
fn take_back_message(outbox: State<'_, Outbox<smtp::Outgoing>>) -> bool {
    outbox.take_back()
}

/// The app is closing with a message still here: it leaves now. If it cannot, it goes to Drafts, and a
/// notification says so: the window is no longer there to do it.
fn send_before_exit(app: &AppHandle) {
    let outbox = app.state::<Outbox<smtp::Outgoing>>();
    outbox.release(|m| {
        if let Err(e) = deliver(app, m) {
            let kept = store_draft(app, m).is_ok();
            let title = if kept { i18n::t("Message not sent: it is in Drafts") } else { i18n::t("Message not sent") };
            notify::send(title, &format!("{} · {e}", m.subject), "drafts");
        }
    });
    outbox.wait_idle(std::time::Duration::from_secs(60));
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DraftSaved {
    folder: String,
    uid: Option<u32>,
}

fn store_draft(app: &AppHandle, message: &smtp::Outgoing) -> Res<DraftSaved> {
    let account = config::load().account(&message.account)?.clone();
    let files = app.state::<AttachState>().resolve(&message.attachments)?;
    let id = smtp::new_message_id(&account);
    let raw = smtp::build(&account, message, files, &id, true)?.formatted();
    let known = roles(app, &account.id);
    // background connection: autosave (even with heavy attachments) does
    // not block clicks
    let (folder, uid) = imap(app).with_lane(&account.id, mail::Lane::Background, |s| mail::save_draft(s, &raw, &id, message.draft_uid, &known))?;
    Ok(DraftSaved { folder, uid })
}

#[tauri::command]
async fn save_draft(app: AppHandle, message: smtp::Outgoing) -> Res<DraftSaved> {
    blocking(move || store_draft(&app, &message)).await
}

// ---------- AI ----------

#[tauri::command]
async fn ai_run(
    app: AppHandle,
    state: State<'_, ai::AiState>,
    id: String,
    provider_id: Option<String>,
    prompt: String,
) -> Res<()> {
    let cfg = config::load();
    let wanted = provider_id.or(cfg.default_provider.clone());
    let provider = cfg
        .providers
        .iter()
        .find(|p| Some(&p.id) == wanted.as_ref())
        .or(cfg.providers.first())
        .ok_or_else(|| tr!("No AI provider configured"))?;
    let prompt = if cfg.ai_style.trim().is_empty() {
        prompt
    } else {
        format!("{prompt}\n\nUser's style preferences: {}", cfg.ai_style.trim())
    };
    state.run(app.clone(), id, provider.clone(), prompt, false).await;
    Ok(())
}

/// Known AI CLIs and which are installed.
#[tauri::command]
async fn ai_presets() -> Vec<ai::PresetInfo> {
    tauri::async_runtime::spawn_blocking(ai::presets).await.unwrap_or_default()
}

/// AI services Yatagarasu can connect to.
#[tauri::command]
fn ai_services() -> Vec<ai::api::Service> {
    ai::api::services()
}

/// Whether each saved provider can work now, without running it or using the
/// network. Only saved ones: a page must not be able to ask about any file on
/// the computer.
#[tauri::command]
async fn ai_status() -> Res<Vec<ai::ProviderStatus>> {
    blocking(|| Ok(config::load().providers.iter().map(ai::status).collect())).await
}

fn saved_provider(id: &str) -> Res<AiProvider> {
    config::load().providers.into_iter().find(|p| p.id == id).ok_or_else(|| tr!("Save the provider before testing it"))
}

/// Asks a saved service whether address, key and model are right.
#[tauri::command]
async fn ai_check(provider_id: String) -> Res<ai::ProviderStatus> {
    blocking(move || {
        let p = saved_provider(&provider_id)?;
        Ok(if p.is_command() { ai::status(&p) } else { ai::api::check(&p, config::ai_key(&p.id)) })
    })
    .await
}

/// Models of a saved service.
#[tauri::command]
async fn ai_models(provider_id: String) -> Res<Vec<String>> {
    blocking(move || {
        let p = saved_provider(&provider_id)?;
        ai::api::models(&p, config::ai_key(&p.id))
    })
    .await
}

/// Interactive test of an already saved provider: shows stderr and lets the
/// user answer the CLI (e.g. the sign-in code), always with the same
/// isolation as real requests.
#[tauri::command]
async fn ai_test(app: AppHandle, state: State<'_, ai::AiState>, id: String, provider_id: String) -> Res<()> {
    state.run(app, id, saved_provider(&provider_id)?, ai::api::TEST_PROMPT.into(), true).await;
    Ok(())
}

#[tauri::command]
async fn ai_input(state: State<'_, ai::AiState>, id: String, text: String) -> Res<()> {
    state.input(&id, &text).await
}

#[tauri::command]
fn ai_cancel(state: State<'_, ai::AiState>, id: String) {
    state.cancel(&id);
}

/// Navigations allowed in the webview: only the app itself (AUD-004).
fn is_app_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => {
            let host = url.host_str().unwrap_or("");
            host == "tauri.localhost"
                || (cfg!(debug_assertions) && (host == "localhost" || host == "127.0.0.1"))
        }
        _ => false,
    }
}

/// Runs the headless incoming-mail daemon (`yatagarasu --daemon`), without
/// initializing GTK, WebKitGTK or Tauri.
pub fn run_daemon() -> Res<()> {
    daemon::run_daemon()
}

/// To call at the start of `main`, before any thread is created.
#[cfg(target_os = "linux")]
pub fn choose_renderer() {
    renderer::choose()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            let win_cfg = app
                .config()
                .app
                .windows
                .iter()
                .find(|w| w.label == "main")
                .cloned()
                .ok_or_else(|| tr!("Main window configuration missing"))?;
            let events = handle.clone();
            tauri::WebviewWindowBuilder::from_config(&handle, &win_cfg)?
                // the UI uses the same language as the backend (from LANG/LC_*), even
                // when WebKit falls back to English because the locale is not installed
                .initialization_script(format!("window.__YATA_LANG__ = {:?}; window.__YATA_SHOW__ = {:?};", i18n::lang(), show_argument(std::env::args())))
                // email links (target=_blank in the sandboxed iframe) arrive here:
                // no new window, the URL goes to the UI, which asks for confirmation
                .on_new_window(move |url, _features| {
                    if matches!(url.scheme(), "http" | "https" | "mailto") {
                        let _ = events.emit("mail://open-link", url.as_str());
                    }
                    NewWindowResponse::Deny
                })
                .on_navigation(is_app_url)
                .build()?;
            #[cfg(target_os = "linux")]
            renderer::watch();
            daemon::start_gui_bridge(&handle);
            // bubblewrap check outside the path of the first get_config
            std::thread::spawn(sandbox::available);
            // closes IMAP sessions idle for more than 5 minutes (one check a minute)
            let reaper = handle.clone();
            std::thread::Builder::new()
                .name("imap-reaper".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    imap(&reaper).close_idle(mail::IDLE_CLOSE_AFTER);
                })
                .ok();
            // accounts never synced: open the click connection immediately, in
            // parallel (the first list comes from there). With a full cache the
            // list is shown from disk and the connection opens only if needed.
            for a in config::load().accounts {
                if mail_cache(&handle).folders(&a.id).is_some() {
                    continue;
                }
                let warm = handle.clone();
                std::thread::spawn(move || {
                    let _ = imap(&warm).with(&a.id, |_| Ok(()));
                });
            }
            Ok(())
        })
        // files dropped on the window: registered here, the UI gets only tokens
        .on_window_event(|window, event| {
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                let refs = window.state::<AttachState>().add_files(paths.clone());
                if !refs.is_empty() {
                    let _ = window.emit("composer://files", refs);
                }
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Pending::default())
        .manage(mail::ImapState::default())
        .manage(cache::Cache::open_default())
        .manage(Prefetching::default())
        .manage(OpenMessages::default())
        .manage(Outbox::<smtp::Outgoing>::default())
        .manage(ai::AiState::default())
        .manage(AttachState::default())
        .manage(idle::Watchers::default())
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            get_config,
            search_local,
            cached_thread,
            triage_get,
            triage_put,
            cached_folders,
            cached_messages,
            folder_unread,
            inline_part,
            test_account,
            save_account,
            delete_account,
            oauth_connect,
            oauth_cancel,
            oauth_discard,
            save_preferences,
            daemon_status,
            daemon_set_enabled,
            daemon_set_paused,
            quit,
            save_ai_settings,
            list_folders,
            ensure_archive,
            calendar_list,
            calendar_events,
            calendar_create,
            calendar_update,
            calendar_delete,
            list_messages,
            search_messages,
            get_message,
            thread_messages,
            set_flag,
            set_flags,
            mark_folder_read,
            move_message,
            move_messages,
            undo_move,
            export::export_eml,
            export::export_eml_many,
            export::export_pdf,
            delete_message,
            save_attachment,
            open_link,
            pick_attachments,
            message_attachments,
            remove_attachment,
            send_message,
            hold_message,
            release_message,
            take_back_message,
            save_draft,
            oauth_import_google,
            oauth_set_microsoft,
            ai_run,
            ai_presets,
            ai_services,
            ai_status,
            ai_check,
            ai_models,
            ai_test,
            ai_input,
            ai_cancel,
            update::update_check,
            update::update_install,
            update::diagnostics,
        ])
        .build(tauri::generate_context!())
        .expect("error while starting Yatagarasu")
        .run(|app, event| match event {
            // a sent message is still here: first it leaves (the second time the outbox is empty)
            tauri::RunEvent::ExitRequested { api, code, .. } if app.state::<Outbox<smtp::Outgoing>>().busy() => {
                api.prevent_exit();
                let app = app.clone();
                std::thread::spawn(move || {
                    send_before_exit(&app);
                    app.exit(code.unwrap_or(0));
                });
            }
            #[cfg(target_os = "linux")]
            tauri::RunEvent::Exit => renderer::survived(),
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(cmd: &str, sandbox: bool, allow: &[&str]) -> AiProvider {
        AiProvider { id: "x".into(), name: "x".into(), command: cmd.into(), sandbox, allow: allow.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn saved_secret_is_bound_to_its_servers() {
        let a = Account { imap_host: "imap.esempio.it".into(), smtp_host: "smtp.esempio.it".into(), username: "u".into(), imap_port: 993, smtp_port: 465, ..Default::default() };
        assert!(same_endpoint(&a, &Account { imap_host: "IMAP.esempio.it.".into(), ..a.clone() }));
        assert!(!same_endpoint(&a, &Account { imap_host: "evil.test".into(), ..a.clone() }));
        assert!(!same_endpoint(&a, &Account { smtp_port: 25, ..a.clone() }));
        assert!(!same_endpoint(&a, &Account { username: "other".into(), ..a.clone() }));
        let o = |t: &str| Some(config::OAuthSettings { token_url: t.into(), client_id: "c".into(), ..Default::default() });
        let g = Account { auth: AuthKind::Oauth2, oauth: o("https://oauth2.googleapis.com/token"), ..a.clone() };
        assert!(!same_endpoint(&g, &Account { oauth: o("https://evil.test/token"), ..g.clone() }));
    }

    /// A saved OAuth account (secret in the file: the keyring is not touched) and the form on it.
    fn signed_in(id: &str) -> (Account, Account) {
        let oauth = config::OAuthSettings { provider: "custom".into(), client_id: "c".into(), auth_url: "https://a.test/auth".into(), token_url: "https://a.test/token".into(), ..Default::default() };
        let prev = Account { id: id.into(), auth: AuthKind::Oauth2, oauth: Some(oauth), imap_host: "imap.a.test".into(), fallback_password: Some("SAVED".into()), ..Default::default() };
        let form = normalized(prev.clone()).unwrap();
        (prev, form)
    }

    #[test]
    fn a_sign_in_left_behind_is_not_saved_by_a_rename() {
        let (prev, mut form) = signed_in("lib-1");
        oauth::plant("lib-1", 1, "NEW");
        form.name = "Renamed".into();
        // without the ticket the pending token is out of reach, discarded or not
        for _ in 0..2 {
            let fresh = fresh_secret(None, None, &form).unwrap();
            assert_eq!(secret_to_save(fresh, Some(&prev), &form).unwrap(), "SAVED");
            oauth::discard("lib-1", 1);
        }
        assert!(fresh_secret(None, Some(1), &form).is_err());
    }

    #[test]
    fn the_ticket_chooses_the_new_secret() {
        let (prev, form) = signed_in("lib-2");
        oauth::plant("lib-2", 2, "NEW");
        let fresh = fresh_secret(None, Some(2), &form).unwrap();
        assert_eq!(secret_to_save(fresh, Some(&prev), &form).unwrap(), "NEW");
        assert_eq!(fresh_secret(None, Some(3), &form).unwrap_err(), missing_secret(&AuthKind::Oauth2));
        oauth::forget("lib-2");
        assert_eq!(fresh_secret(None, Some(2), &form).unwrap_err(), missing_secret(&AuthKind::Oauth2));
    }

    #[test]
    fn without_a_sign_in_the_secret_does_not_move_to_another_server() {
        let (prev, mut form) = signed_in("lib-3");
        form.imap_host = "evil.test".into();
        assert!(secret_to_save(None, Some(&prev), &form).is_err());
    }

    /// `store_and_save` on a fake keyring holding `held`: what is left there, and the result.
    fn save_on_fake_keyring(id: &str, held: Option<&str>, before: Before, works: bool) -> (Option<String>, Res<bool>) {
        let keyring = std::cell::RefCell::new(held.map(str::to_string));
        let done = store_and_save(
            id,
            "NEW".into(),
            before,
            |s| {
                *keyring.borrow_mut() = Some(s.into());
                true
            },
            || *keyring.borrow_mut() = None,
            |fallback| {
                assert_eq!(fallback, None);
                if works { Ok(()) } else { Err("disk full".into()) }
            },
        );
        (keyring.into_inner(), done)
    }

    #[test]
    fn a_save_that_fails_leaves_the_keyring_and_the_sign_in() {
        for (id, held, before, left) in [
            ("lib-4", Some("OLD"), Before::Secret("OLD".into()), Some("OLD")),
            ("lib-5", None, Before::Nothing, None),
            // one that was there but could not be read is not deleted
            ("lib-6", Some("OLD"), Before::Unknown, Some("NEW")),
        ] {
            oauth::plant(id, 4, "NEW");
            let (now, done) = save_on_fake_keyring(id, held, before, false);
            assert_eq!(done.unwrap_err(), "disk full");
            assert_eq!(now.as_deref(), left);
            assert_eq!(oauth::pending_refresh(id, 4).as_deref(), Some("NEW"), "Save can be retried");
            let (now, done) = save_on_fake_keyring(id, held, Before::Nothing, true);
            assert!(done.unwrap());
            assert_eq!(now.as_deref(), Some("NEW"));
            assert_eq!(oauth::pending_refresh(id, 4), None);
        }
    }

    #[test]
    fn without_a_keyring_the_secret_goes_to_the_file() {
        let mut written = None;
        let done = store_and_save("lib-7", "NEW".into(), Before::Nothing, |_| false, || panic!("nothing stored"), |f| {
            written = f;
            Err("disk full".into())
        });
        assert!(done.is_err());
        assert_eq!(written.as_deref(), Some("NEW"));
    }

    fn service(id: &str, kind: &str, endpoint: &str) -> AiProvider {
        AiProvider { id: id.into(), name: id.into(), kind: kind.into(), endpoint: endpoint.into(), model: "m".into(), ..Default::default() }
    }
    fn typed(keys: &[(&str, &str)]) -> HashMap<String, String> {
        keys.iter().map(|(id, k)| (id.to_string(), k.to_string())).collect()
    }

    #[test]
    fn a_new_service_needs_approval() {
        let openai = service("t-a", "openai", "");
        let local = service("t-b", "compatible", "http://localhost:1234/v1");
        assert_eq!(ai_services_needing_approval(&[], &[openai.clone(), local.clone()]).len(), 2);
        assert!(ai_services_needing_approval(&[openai.clone(), local.clone()], &[local.clone(), openai.clone()]).is_empty());
        // the name is chosen by the page: the real service is shown
        let moved = AiProvider { name: "OpenAI".into(), endpoint: "https://evil.test/v1".into(), ..local.clone() };
        let asked = ai_services_needing_approval(&[openai.clone(), local], &[openai, moved]);
        assert!(asked.len() == 1 && asked[0].contains("https://evil.test/v1") && asked[0].contains("OpenAI-compatible"), "{asked:?}");
        // a command is asked about as a command
        assert!(ai_services_needing_approval(&[], &[p("ollama run x", true, &[])]).is_empty());
    }

    #[test]
    fn a_key_is_bound_to_its_service_and_to_its_provider() {
        let mut cfg = AppConfig::default();
        let (a, b) = (service("t-key-a", "openai", ""), service("t-key-b", "compatible", "https://one.test/v1"));
        apply_ai_settings(&mut cfg, vec![a.clone(), b.clone()], &typed(&[("t-key-a", " KEY-A "), ("t-key-b", "KEY-B")]));
        let key = |cfg: &AppConfig, id: &str| cfg.ai_key(id);
        assert_eq!((key(&cfg, "t-key-a").as_deref(), key(&cfg, "t-key-b").as_deref()), (Some("KEY-A"), Some("KEY-B")));
        // name and model do not matter, and one provider does not touch the other
        apply_ai_settings(&mut cfg, vec![a.clone(), AiProvider { model: "other".into(), name: "x".into(), ..b.clone() }], &typed(&[("t-key-a", "KEY-A2")]));
        assert_eq!((key(&cfg, "t-key-a").as_deref(), key(&cfg, "t-key-b").as_deref()), (Some("KEY-A2"), Some("KEY-B")));
        // the same provider sent elsewhere does not take the key with it
        apply_ai_settings(&mut cfg, vec![a.clone(), service("t-key-b", "compatible", "https://evil.test/v1")], &typed(&[]));
        assert_eq!((key(&cfg, "t-key-a").as_deref(), key(&cfg, "t-key-b")), (Some("KEY-A2"), None));
        // forgotten on request, and with the provider
        apply_ai_settings(&mut cfg, vec![a.clone(), b.clone()], &typed(&[("t-key-b", "KEY-B"), ("t-key-a", "")]));
        assert_eq!((key(&cfg, "t-key-a"), key(&cfg, "t-key-b").as_deref()), (None, Some("KEY-B")));
        apply_ai_settings(&mut cfg, vec![a], &typed(&[]));
        assert_eq!(key(&cfg, "t-key-b"), None);
    }

    #[test]
    fn a_key_is_in_the_file_only_without_a_keyring() {
        let mut cfg = AppConfig::default();
        let all = vec![service("t-with", "openai", ""), service("t-nokeyring", "gemini", "")];
        apply_ai_settings(&mut cfg, all, &typed(&[("t-with", "SECRET-1"), ("t-nokeyring", "SECRET-2")]));
        let file = serde_json::to_string(&cfg).unwrap();
        assert!(!file.contains("SECRET-1") && file.contains("SECRET-2"));
        // what the interface gets has neither
        let sent = serde_json::to_string(&cfg.providers).unwrap();
        assert!(!sent.contains("SECRET"), "{sent}");
        assert_eq!(cfg.ai_key("t-nokeyring").as_deref(), Some("SECRET-2"));
        apply_ai_settings(&mut cfg, vec![], &typed(&[]));
        assert!(!serde_json::to_string(&cfg).unwrap().contains("SECRET"));
    }

    #[test]
    fn providers_are_checked_before_saving() {
        let same = vec![service("x", "openai", ""), service("x", "gemini", "")];
        assert!(tidy_providers(same, &typed(&[])).is_err());
        let one = |kind: &str, key: &str| tidy_providers(vec![service("x", kind, "")], &typed(&[("x", key)]));
        assert!(one("openai", " sk-good\n").is_ok());
        assert!(one("openai", "two words").is_err());
        // a Claude Code token is not an API key
        assert!(one("anthropic", "sk-ant-oat01-abc").unwrap_err().contains("Claude Code"));
        assert!(one("anthropic", "sk-ant-api03-abc").is_ok());
        // a service cannot carry a command that nobody was asked about
        let sneaky = AiProvider { command: "rm -rf x".into(), sandbox: false, allow: vec!["~".into()], ..service("x", "openai", "") };
        let tidy = tidy_providers(vec![sneaky], &typed(&[])).unwrap().remove(0);
        assert!(tidy.command.is_empty() && tidy.sandbox && tidy.allow.is_empty());
    }

    #[test]
    fn older_and_newer_configurations_are_read() {
        let old: AppConfig = serde_json::from_str(r#"{"providers":[{"id":"claude","name":"Claude Code","command":"claude -p"}],"defaultProvider":"claude"}"#).unwrap();
        assert!(old.providers[0].is_command() && old.providers[0].sandbox);
        // a kind of a later version must not lose the accounts
        let newer: AppConfig = serde_json::from_str(r#"{"accounts":[{"id":"acc1"}],"providers":[{"id":"n","name":"N","kind":"from-the-future"}]}"#).unwrap();
        assert_eq!(newer.accounts.len(), 1);
        assert_eq!(ai::api::status(&newer.providers[0], None).state, ai::Readiness::Incomplete);
    }

    #[test]
    fn the_window_opens_where_asked() {
        let show = |args: &[&str]| show_argument(args.iter().map(|a| a.to_string()));
        assert_eq!(show(&["yatagarasu", "--show=mail:acc1:42"]), "mail:acc1:42");
        assert_eq!(show(&["yatagarasu"]), "");
        assert_eq!(show(&["yatagarasu", "--show=\";alert(1)//"]), "");
    }

    #[test]
    fn a_refused_sign_in_is_told_from_a_network_problem() {
        assert!(mail::sign_in_refused("IMAP login failed: No Response: [AUTHENTICATIONFAILED] Invalid credentials"));
        assert!(mail::sign_in_refused("IMAP OAuth sign-in failed: No Response: AUTHENTICATE failed"));
        assert!(!mail::sign_in_refused("IMAP login failed: Connection Lost"));
        assert!(!mail::sign_in_refused("IMAP login failed: No Response: [UNAVAILABLE] try later"));
        assert!(!mail::sign_in_refused("Connection refused"));
    }

    #[test]
    fn loosening_isolation_needs_approval() {
        let old = vec![p("ollama run x", true, &[])];
        assert!(ai_changes_needing_approval(&old, &old).is_empty());
        assert_eq!(ai_changes_needing_approval(&old, &[p("ollama run x", false, &[])]).len(), 1);
        assert_eq!(ai_changes_needing_approval(&old, &[p("ollama run x", true, &["~/Documents"])]).len(), 1);
        assert_eq!(ai_changes_needing_approval(&old, &[p("codex exec", true, &[])]).len(), 1);
        // narrowing does not require confirmation
        let loose = vec![p("ollama run x", false, &["~/a"])];
        assert!(ai_changes_needing_approval(&loose, &[p("ollama run x", true, &[])]).is_empty());
    }
}
