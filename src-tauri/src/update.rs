//! Automatic updates and diagnostic information.
//!
//! Updates are downloaded from the repository's GitHub releases (endpoint in
//! `tauri.conf.json`) and installed only if the signature matches the embedded
//! public key. Everything goes through here: the webview, which also renders
//! email, has no permission on the plugin.

use crate::{config, sandbox, Res};
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Update found by the last check, waiting for the user to install it.
#[derive(Default)]
pub struct Pending(Mutex<Option<Update>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current: String,
    notes: Option<String>,
}

/// Format of the installed package. `None` = binary started outside a package
/// (development, `target/release`): no updates, there would be nothing to replace.
fn bundle() -> Option<&'static str> {
    use tauri::utils::config::BundleType;
    match tauri::utils::platform::bundle_type()? {
        BundleType::AppImage => Some("AppImage"),
        BundleType::Deb => Some("deb"),
        BundleType::Rpm => Some("rpm"),
        _ => None,
    }
}

#[tauri::command]
pub async fn update_check(app: AppHandle, pending: State<'_, Pending>) -> Res<Option<UpdateInfo>> {
    if bundle().is_none() {
        return Ok(None);
    }
    let found = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| tr!("Could not check for updates: {0}", e))?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone().filter(|b| !b.trim().is_empty()),
    });
    *pending.0.lock().unwrap_or_else(|e| e.into_inner()) = found;
    Ok(info)
}

/// Downloads, verifies the signature, installs and restarts. For .deb and .rpm the
/// system asks for the administrator password (pkexec).
#[tauri::command]
pub async fn update_install(app: AppHandle, pending: State<'_, Pending>) -> Res<()> {
    let update = pending
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .ok_or_else(|| tr!("No update to install: check again"))?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| tr!("Update not installed: {0}", e))?;
    crate::daemon::refresh_after_update();
    app.restart();
}

/// Summary for bug reports: version, system, accounts (servers and sign-in type
/// only, never addresses or names), keyring and assistant. Always in English: it
/// is read by whoever maintains the app.
#[tauri::command]
pub async fn diagnostics(app: AppHandle) -> Res<String> {
    let version = app.package_info().version.to_string();
    tokio::task::spawn_blocking(move || {
        let cfg = config::load();
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| "-".into());
        let os = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
            })
            .unwrap_or_else(|| std::env::consts::OS.into());
        let mut out = vec![
            format!("Yatagarasu {version} ({})", bundle().unwrap_or("not installed from a package")),
            format!("System: {os}, {}", std::env::consts::ARCH),
            format!("Desktop: {} on {}", env("XDG_CURRENT_DESKTOP"), env("XDG_SESSION_TYPE")),
            format!("AI isolation (bubblewrap): {}", if sandbox::available() { "yes" } else { "no" }),
            crate::daemon::diagnostic_line(),
            format!("AI programs configured: {}", cfg.providers.len()),
            format!("Accounts: {}", cfg.accounts.len()),
        ];
        for (i, a) in cfg.accounts.iter().enumerate() {
            let auth = match a.auth {
                config::AuthKind::Password => "password",
                config::AuthKind::Oauth2 => "OAuth",
            };
            let secret = if config::uses_fallback_password(a) {
                "secret in the configuration file"
            } else if config::has_secret(a) {
                "secret in the keyring"
            } else {
                "secret missing"
            };
            out.push(format!(
                "  {}. IMAP {}:{} · SMTP {}:{} · {auth} · {secret}",
                i + 1,
                a.imap_host,
                a.imap_port,
                a.smtp_host,
                a.smtp_port
            ));
        }
        Ok(out.join("\n"))
    })
    .await
    .map_err(|e| e.to_string())?
}
