//! Which renderer WebKitGTK uses on Wayland.
//!
//! With the DMA-BUF renderer pages are composited by the GPU. Without it
//! (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) the main thread paints every frame of a
//! scroll by itself. But on KDE Plasma a window drawn with DMA-BUF was seen to
//! stop repainting until it was resized, so there the slower one stays.
//! Elsewhere the GPU is used, and if the app does not survive its first seconds
//! with it (some drivers end the connection to the compositor), after two such
//! starts this version goes back to the slower renderer by itself.
//! Whoever sets the variable decides: 0 = GPU, 1 = no GPU.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const VARIABLE: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// starts with the GPU in a row that did not get past the first seconds
const FAILURES: u32 = 2;
/// a driver that does not work ends the app at the first frames
const SURVIVED_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

/// this start left its mark in the file, and has to take it away
static ON_TRIAL: AtomicBool = AtomicBool::new(false);

fn mark() -> Option<PathBuf> {
    crate::config::config_dir().ok().map(|d| d.join("gpu-start"))
}

/// Starts of this version that did not survive; another version tries again.
fn failures(file: &Path) -> u32 {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.trim().split_once(' ').filter(|(version, _)| *version == VERSION).and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

fn is_wayland(var: impl Fn(&str) -> Option<String>) -> bool {
    // GDK_BACKEND=x11 forces XWayland even in a Wayland session
    if var("GDK_BACKEND").is_some_and(|b| b.trim().starts_with("x11")) {
        return false;
    }
    var("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("wayland")) || var("WAYLAND_DISPLAY").is_some()
}

fn is_plasma(var: impl Fn(&str) -> Option<String>) -> bool {
    var("XDG_CURRENT_DESKTOP").is_some_and(|d| d.split(':').any(|x| x.eq_ignore_ascii_case("kde"))) || var("KDE_FULL_SESSION").is_some()
}

/// To call at the start of `main`, before any thread is created.
pub fn choose() {
    let var = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
    if var(VARIABLE).is_some() || !is_wayland(var) {
        return;
    }
    let file = mark();
    let failed = file.as_deref().map_or(0, failures);
    if is_plasma(var) || failed >= FAILURES {
        // SAFETY: we are at the start of main, before any thread is created.
        unsafe { std::env::set_var(VARIABLE, "1") };
        return;
    }
    if let Some(file) = file {
        // no folder yet (first start of all): nothing to write in, and nothing is lost
        ON_TRIAL.store(std::fs::write(file, format!("{VERSION} {}\n", failed + 1)).is_ok(), Ordering::Relaxed);
    }
}

/// The window is open: if the app is still here in a few seconds, the renderer works.
pub fn watch() {
    if ON_TRIAL.load(Ordering::Relaxed) {
        std::thread::spawn(|| {
            std::thread::sleep(SURVIVED_AFTER);
            survived();
        });
    }
}

/// Also at a normal exit: closing the app at once is not a failure.
pub fn survived() {
    if ON_TRIAL.swap(false, Ordering::Relaxed) {
        if let Some(file) = mark() {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn the_session_is_recognized() {
        assert!(is_wayland(env(&[("XDG_SESSION_TYPE", "wayland")])));
        assert!(is_wayland(env(&[("WAYLAND_DISPLAY", "wayland-1")])));
        assert!(!is_wayland(env(&[("XDG_SESSION_TYPE", "x11")])));
        assert!(!is_wayland(env(&[("XDG_SESSION_TYPE", "wayland"), ("GDK_BACKEND", "x11")])));
        assert!(is_plasma(env(&[("XDG_CURRENT_DESKTOP", "KDE")])));
        assert!(is_plasma(env(&[("KDE_FULL_SESSION", "true")])));
        assert!(!is_plasma(env(&[("XDG_CURRENT_DESKTOP", "Hyprland")])));
        assert!(!is_plasma(env(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")])));
    }

    #[test]
    fn failed_starts_count_for_this_version_only() {
        let file = std::env::temp_dir().join(format!("yata-gpu-start-{}", std::process::id()));
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            failures(&file)
        };
        assert_eq!(read(&format!("{VERSION} 2\n")), 2);
        assert_eq!(read("0.0.1 2\n"), 0);
        assert_eq!(read("broken"), 0);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(failures(&file), 0);
    }
}
