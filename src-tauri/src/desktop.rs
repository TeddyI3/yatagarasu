//! Desktop integration without extra plugins: opening links in the browser,
//! "show in folder" and system notifications (D-Bus on Linux).
//! No shell: programs receive the URL as a single argument.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use url::Url;

/// Opens only well-formed http(s)/mailto URLs in the default browser.
pub fn open_url(raw: &str) -> Result<(), String> {
    let url = Url::parse(raw).map_err(|_| tr!("Invalid address"))?;
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return Err(tr!("Link type not allowed"));
    }
    launch(url.as_str())
}

fn launch(target: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", target]);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(reap)
        .map_err(|e| tr!("Could not open the browser: {0}", e))
}

/// Waits for the child process in a thread: without `wait()` it would stay
/// `<defunct>` as long as Yatagarasu is open.
fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Shows a file in the file manager (selected, if possible).
pub fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let uri = Url::from_file_path(path).map_err(|_| tr!("Invalid path"))?;
        let shown = dbus::blocking::Connection::new_session().ok().and_then(|c| {
            let proxy = c.with_proxy("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", std::time::Duration::from_secs(3));
            proxy
                .method_call::<(), _, _, _>("org.freedesktop.FileManager1", "ShowItems", (vec![uri.to_string()], ""))
                .ok()
        });
        if shown.is_some() {
            return Ok(());
        }
        launch(&path.parent().unwrap_or(path).to_string_lossy())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg("-R").arg(path).spawn().map(reap).map_err(|e| e.to_string())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(format!("/select,{}", path.display())).spawn().map(reap).map_err(|e| e.to_string())
    }
}

/// Path to the persistent executable of Yatagarasu: inside an AppImage this is
/// `$APPIMAGE` (because `current_exe()` points to the ephemeral `/tmp/.mount_*`).
pub fn current_executable() -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(appimage);
        if p.is_file() {
            return validated_exe(p);
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    validated_exe(exe)
}

fn validated_exe(path: PathBuf) -> Result<PathBuf, String> {
    let s = path.to_string_lossy();
    if s.is_empty() || s.chars().any(|c| matches!(c, '\0' | '\n' | '\r')) {
        return Err(tr!("Invalid executable path"));
    }
    Ok(path)
}

/// Launches the Yatagarasu window detached (from a notification or the tray
/// while it is closed). `target`: what to show (see src/lib/tray.ts). `token`:
/// from the click, to come to the front on Wayland.
///
/// From a daemon run by systemd the window gets a unit of its own: a child of
/// the daemon would be in its service, and closed with it.
pub fn launch_app(target: &str, token: &str) -> Result<(), String> {
    let exe = current_executable()?;
    let show = (!target.is_empty()).then(|| format!("--show={target}"));
    #[cfg(target_os = "linux")]
    if std::env::var_os("INVOCATION_ID").is_some() {
        let mut run = Command::new("systemd-run");
        run.args(["--user", "--collect", "--quiet"]);
        if !token.is_empty() {
            run.arg(format!("--setenv=XDG_ACTIVATION_TOKEN={token}"));
        }
        run.arg("--").arg(&exe).args(&show).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if run.status().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    let mut cmd = Command::new(&exe);
    cmd.args(&show);
    #[cfg(target_os = "linux")]
    inherit_graphical_env(&mut cmd);
    if !token.is_empty() {
        cmd.env("XDG_ACTIVATION_TOKEN", token);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(reap)
        .map_err(|e| tr!("Could not open Yatagarasu: {0}", e))
}

/// If the daemon was started by `systemd --user` before the graphical session
/// imported `DISPLAY`/`WAYLAND_DISPLAY`, pull those variables from systemd's
/// current user environment so launching the GUI succeeds.
#[cfg(target_os = "linux")]
fn inherit_graphical_env(cmd: &mut Command) {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some() {
        return;
    }
    let Ok(out) = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    const KEYS: &[&str] = &[
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "XAUTHORITY",
    ];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some((k, v)) = line.split_once('=')
            && KEYS.contains(&k)
            && !v.is_empty()
            && std::env::var_os(k).is_none()
        {
            cmd.env(k, v);
        }
    }
}

/// System notification. On Linux it uses org.freedesktop.Notifications; the text
/// is passed as data, but notification servers interpret a subset of markup,
/// so we neutralize it. Returns the notification ID (used to match click
/// actions back to Yatagarasu).
pub fn notify(title: &str, body: &str) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        use dbus::arg::{PropMap, Variant};
        use std::sync::{Mutex, OnceLock};
        // one session bus connection for the whole app, recreated only if it drops
        static BUS: OnceLock<Mutex<Option<dbus::blocking::Connection>>> = OnceLock::new();
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let actions = vec!["default".to_string(), crate::i18n::t("Open").to_string()];
        let send = |c: &dbus::blocking::Connection| -> Option<u32> {
            let proxy = c.with_proxy("org.freedesktop.Notifications", "/org/freedesktop/Notifications", std::time::Duration::from_secs(3));
            let mut hints = PropMap::new();
            hints.insert("desktop-entry".into(), Variant(Box::new("yatagarasu".to_string())));
            hints.insert("category".into(), Variant(Box::new("email.arrived".to_string())));
            proxy
                .method_call::<(u32,), _, _, _>(
                    "org.freedesktop.Notifications",
                    "Notify",
                    ("Yatagarasu", 0u32, "mail-unread", esc(title), esc(body), actions.clone(), hints, -1i32),
                )
                .ok()
                .map(|(id,)| id)
                .filter(|&id| id != 0)
        };
        let mut bus = BUS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
        if let Some(c) = bus.as_ref()
            && let Some(id) = send(c)
        {
            return Some(id);
        }
        *bus = dbus::blocking::Connection::new_session().ok();
        bus.as_ref().and_then(send)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body);
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_links_open() {
        assert!(super::open_url("file:///etc/passwd").is_err());
        assert!(super::open_url("javascript:alert(1)").is_err());
        assert!(super::open_url("smb://host/share").is_err());
    }
}
