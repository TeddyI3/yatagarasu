// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Yatagarasu {}\n\nUsage:\n  yatagarasu            Start the mail and calendar client\n  yatagarasu --daemon   Run the headless incoming-mail daemon (Linux)\n",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    if args.iter().any(|a| a == "--daemon") {
        if let Err(e) = yatagarasu_lib::run_daemon() {
            eprintln!("yatagarasu --daemon: {e}");
            std::process::exit(1);
        }
        return;
    }

    // WebKitGTK: with the DMA-BUF renderer, under Wayland (seen on KDE Plasma)
    // the window stops repainting until it is resized, while still receiving
    // clicks. The shared-memory renderer does not have the problem but uses more
    // CPU, so it is used only in Wayland sessions: X11 keeps the GPU path.
    // Anyone who wants to choose sets the variable themselves
    // (0 = DMA-BUF on Wayland too).
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() && is_wayland() {
        // SAFETY: we are at the start of main, before any thread is created.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    yatagarasu_lib::run()
}

#[cfg(target_os = "linux")]
fn is_wayland() -> bool {
    // GDK_BACKEND=x11 forces XWayland even in a Wayland session
    if std::env::var("GDK_BACKEND").is_ok_and(|b| b.trim().starts_with("x11")) {
        return false;
    }
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland")) || std::env::var_os("WAYLAND_DISPLAY").is_some()
}
