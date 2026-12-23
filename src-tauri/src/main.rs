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

    #[cfg(target_os = "linux")]
    yatagarasu_lib::choose_renderer();
    yatagarasu_lib::run()
}
