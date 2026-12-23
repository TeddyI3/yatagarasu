//! Always-on headless incoming-mail daemon (`yatagarasu --daemon`), D-Bus
//! coordination with the GUI, and Linux `systemd --user` / XDG autostart
//! service management.
//!
//! Architecture on Linux:
//! - `yatagarasu --daemon` starts before GTK/WebKit/Tauri are ever initialized,
//!   claims `com.yatagarasu.Daemon` on the session bus, and keeps one IMAP IDLE
//!   connection per account with ~0 wake-ups/s at rest (`poll(-1)` on the D-Bus
//!   socket + a self-pipe for IDLE events, sleep/wake and POSIX signals).
//! - When the GUI is open it connects to `com.yatagarasu.Daemon`: it stops its
//!   own local `idle::Watchers` (so there is never a duplicate IDLE socket or
//!   duplicate notification) and forwards `MailChanged` / `IdleHealth` signals
//!   to the webview. If the daemon stops, the GUI transparently falls back to
//!   its local watchers.
//! - Clicking a system notification triggers `org.freedesktop.Notifications`
//!   `ActionInvoked`, which activates the open GUI window via
//!   `com.yatagarasu.App.Show()` or launches Yatagarasu if closed, on the message.
//! - The daemon shows an icon in the system tray (tray.rs), with a menu to open
//!   the window somewhere, check for mail, pause, resume, restart and quit. Its
//!   state is computed here, from the watchers, and nowhere else.
//! - Listening to `org.freedesktop.login1.Manager.PrepareForSleep` on the
//!   system bus immediately reconnects IMAP IDLE after laptop resume.

use crate::idle::{self, Sink};
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DaemonStatus {
    /// `"systemd"` | `"autostart"` | `"unsupported"`
    pub backend: &'static str,
    /// Installed and enabled to start at login.
    pub enabled: bool,
    /// `com.yatagarasu.Daemon` is currently running on the session bus.
    pub running: bool,
    /// What the daemon says of itself: `"starting"` | `"running"` | `"paused"` | `"error"`; `"stopped"` without one.
    pub state: String,
    /// The same in words, with the accounts that are not connected.
    pub detail: String,
    /// This desktop has a tray for the icon.
    pub tray: bool,
}

#[cfg(not(target_os = "linux"))]
fn unsupported() -> DaemonStatus {
    DaemonStatus { backend: "unsupported", enabled: false, running: false, state: "stopped".into(), detail: String::new(), tray: false }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChangedPayload {
    account: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HealthPayload {
    account: String,
    ok: bool,
}

/// Sink used when the GUI runs its own local IDLE watchers (no daemon active).
pub struct TauriSink {
    app: AppHandle,
    #[cfg(target_os = "linux")]
    notified: linux::Notified,
}

impl TauriSink {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            #[cfg(target_os = "linux")]
            notified: linux::local_notified(),
        }
    }
}

impl Sink for TauriSink {
    fn changed(&self, account: &str) {
        let _ = self.app.emit("mail://changed", ChangedPayload { account: account.to_string() });
    }

    fn health(&self, account: &str, ok: bool) {
        let _ = self.app.emit("mail://idle", HealthPayload { account: account.to_string(), ok });
    }

    fn notified(&self, id: u32, target: String) {
        #[cfg(target_os = "linux")]
        linux::remember_notification(&self.notified, id, target);
        #[cfg(not(target_os = "linux"))]
        let _ = (id, target);
    }
}

pub fn tauri_sink(app: &AppHandle) -> Arc<dyn Sink> {
    Arc::new(TauriSink::new(app.clone()))
}

/// Runs the headless incoming-mail daemon (`yatagarasu --daemon`).
pub fn run_daemon() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::run_daemon()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(tr!("The background mail daemon is available on Linux only."))
    }
}

/// Starts the D-Bus bridge in the GUI (or local IDLE watchers directly on
/// non-Linux / systems without a session bus).
pub fn start_gui_bridge(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        linux::start_gui_bridge(app.clone());
    }
    #[cfg(not(target_os = "linux"))]
    {
        app.state::<idle::Watchers>().sync(tauri_sink(app));
    }
}

/// Emits the current IDLE health (from the running daemon, or from the GUI's
/// local watchers) to the webview so `idleOk` is up to date right after boot.
pub fn emit_initial_health(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    if let Some(health) = linux::daemon_health() {
        for (account, ok) in health {
            let _ = app.emit("mail://idle", HealthPayload { account, ok });
        }
        return;
    }
    for (account, ok) in app.state::<idle::Watchers>().health_snapshot() {
        let _ = app.emit("mail://idle", HealthPayload { account, ok });
    }
}

/// Tells the running daemon to reload configuration and sync watchers; falls
/// back to syncing the GUI's local watchers if the daemon is not running.
pub fn sync_or_reload(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    if linux::call_reload() {
        return;
    }
    app.state::<idle::Watchers>().sync(tauri_sink(app));
}

/// Tells the running daemon to reload configuration and restart one account's
/// watcher; falls back to restarting the GUI's local watcher.
pub fn restart_account(app: &AppHandle, id: &str) {
    #[cfg(target_os = "linux")]
    if linux::call_restart(id) {
        return;
    }
    app.state::<idle::Watchers>().restart(tauri_sink(app), id);
}

pub fn status() -> DaemonStatus {
    #[cfg(target_os = "linux")]
    {
        linux::status()
    }
    #[cfg(not(target_os = "linux"))]
    {
        unsupported()
    }
}

pub fn set_enabled(enabled: bool) -> Result<DaemonStatus, String> {
    #[cfg(target_os = "linux")]
    {
        linux::set_enabled(enabled)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enabled;
        Err(tr!("The background mail daemon is available on Linux only."))
    }
}

/// Pauses or resumes the running daemon.
pub fn set_paused(paused: bool) -> Result<DaemonStatus, String> {
    #[cfg(target_os = "linux")]
    {
        linux::set_paused(paused)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = paused;
        Err(tr!("The background mail daemon is available on Linux only."))
    }
}

/// Stops the running daemon until the next login, or until the window opens again.
pub fn quit() {
    #[cfg(target_os = "linux")]
    linux::quit();
}

/// After an in-app package update, refreshes the enabled background daemon so
/// it runs the newly installed binary.
pub fn refresh_after_update() {
    #[cfg(target_os = "linux")]
    {
        linux::refresh_after_update();
    }
}

/// One-line summary for Settings → Show diagnostics (no personal data).
pub fn diagnostic_line() -> String {
    let st = status();
    match st.backend {
        "unsupported" => "Background mail daemon: unsupported".into(),
        b => format!(
            "Background mail daemon: {} ({b}), {}",
            if st.enabled { "enabled" } else { "disabled" },
            if st.running { format!("{}, tray: {}", st.state, if st.tray { "yes" } else { "no" }) } else { "stopped".into() }
        ),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{ChangedPayload, DaemonStatus, HealthPayload, tauri_sink};
    use crate::{config, desktop, idle, oauth, tray};
    use dbus::{
        blocking::{
            stdintf::org_freedesktop_dbus::RequestNameReply,
            Connection,
        },
        channel::{BusType, Channel, MatchingReceiver, Sender},
        message::MatchRule,
        Message,
    };
    use std::{
        collections::VecDeque,
        ffi::{c_int, c_short, c_ulong, c_void},
        fs,
        io::{Read, Write},
        os::unix::{
            fs::OpenOptionsExt,
            io::AsRawFd,
            net::UnixStream,
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::{
            atomic::{AtomicBool, AtomicI32, Ordering},
            mpsc, Arc, Mutex, OnceLock,
        },
        time::{Duration, Instant},
    };
    use tauri::{AppHandle, Emitter, Manager};

    pub const DAEMON_BUS_NAME: &str = "com.yatagarasu.Daemon";
    pub const DAEMON_PATH: &str = "/com/yatagarasu/Daemon";
    pub const DAEMON_IFACE: &str = "com.yatagarasu.Daemon";

    pub const APP_BUS_NAME: &str = "com.yatagarasu.App";
    pub const APP_PATH: &str = "/com/yatagarasu/App";
    pub const APP_IFACE: &str = "com.yatagarasu.App";

    pub const SERVICE_NAME: &str = "yatagarasu-mail.service";
    pub const AUTOSTART_NAME: &str = "yatagarasu-daemon.desktop";

    const MAX_TRACKED_NOTIFICATIONS: usize = 64;
    const DBUS_CALL_TIMEOUT: Duration = Duration::from_secs(3);

    // POSIX signal numbers (identical across Linux architectures)
    const SIGHUP: c_int = 1;
    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;

    const POLLIN: c_short = 0x0001;
    const POLLOUT: c_short = 0x0004;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
        fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> usize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    }

    /// Write end of the daemon's wakeup socketpair, accessed only from the
    /// async-signal-safe POSIX signal handler.
    static SIGNAL_WAKE_FD: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_posix_signal(sig: c_int) {
        let fd = SIGNAL_WAKE_FD.load(Ordering::Relaxed);
        if fd < 0 {
            return;
        }
        let byte = if sig == SIGHUP { b'R' } else { b'Q' };
        // SAFETY: POSIX guarantees `write(2)` is async-signal-safe; `fd` is
        // non-blocking and valid while `SIGNAL_WAKE_FD >= 0`.
        unsafe {
            let _ = write(fd, (&byte as *const u8).cast::<c_void>(), 1);
        }
    }

    /// Notifications on screen, and what a click on each opens.
    pub type Notified = Arc<Mutex<VecDeque<(u32, String)>>>;

    pub fn local_notified() -> Notified {
        static IDS: OnceLock<Notified> = OnceLock::new();
        IDS.get_or_init(Default::default).clone()
    }

    /// Keeps what a click on a notification opens. Also after it is closed: a desktop with a
    /// history (Noctalia, KDE) closes it when its time is over, and lets it be clicked later.
    pub fn remember_notification(ids: &Mutex<VecDeque<(u32, String)>>, id: u32, target: String) {
        let mut q = ids.lock().unwrap_or_else(|p| p.into_inner());
        q.retain(|(x, _)| *x != id);
        if q.len() >= MAX_TRACKED_NOTIFICATIONS {
            q.pop_front();
        }
        q.push_back((id, target));
    }

    fn target_of(ids: &Mutex<VecDeque<(u32, String)>>, id: u32) -> Option<String> {
        ids.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(x, _)| *x == id).map(|(_, target)| target.clone())
    }

    /// Calls `open` with the target of one of our notifications when it is clicked, and with the
    /// token that lets a window come to the front on Wayland, which arrives just before.
    fn on_notification_click(conn: &Connection, ids: Notified, open: impl Fn(String, String) + Send + 'static) {
        // NameOwnerChanged has other readers on this connection: each gets it, not only the first
        conn.set_signal_match_mode(true);
        const NAME: &str = "org.freedesktop.Notifications";
        let token: Arc<Mutex<(u32, String)>> = Arc::default();
        {
            let token = token.clone();
            let rule = MatchRule::new_signal(NAME, "ActivationToken").with_sender(NAME);
            let _ = conn.add_match(rule, move |given: (u32, String), _: &Connection, _: &Message| {
                *token.lock().unwrap_or_else(|p| p.into_inner()) = given;
                true
            });
        }
        {
            let ids = ids.clone();
            let rule = MatchRule::new_signal(NAME, "ActionInvoked").with_sender(NAME);
            let _ = conn.add_match(rule, move |(id, action): (u32, String), _: &Connection, _: &Message| {
                if action == "default" && let Some(target) = target_of(&ids, id) {
                    let (of, token) = std::mem::take(&mut *token.lock().unwrap_or_else(|p| p.into_inner()));
                    open(target, if of == id { token } else { String::new() });
                }
                true
            });
        }
        // a server that starts again counts from 1: those numbers are not ours any more
        // (add_match has no arg0: without it, every program that comes and goes would wake us)
        let rule = format!("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{NAME}'");
        if conn.add_match_no_cb(&rule).is_ok() {
            conn.start_receive(
                MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged").with_sender("org.freedesktop.DBus"),
                Box::new(move |msg: Message, _: &Connection| {
                    if msg.read1::<&str>() == Ok(NAME) {
                        ids.lock().unwrap_or_else(|p| p.into_inner()).clear();
                    }
                    true
                }),
            );
        }
    }

    // ---------- Daemon process (`yatagarasu --daemon`) ----------

    enum DaemonEvent {
        Changed(String),
        Health(String, bool),
        Notified(u32, String),
        /// the computer woke up
        Resume,
        /// chosen in the tray, or asked on D-Bus
        Do(tray::Action, String),
        /// nothing to do but look at the state again
        Tick,
        Stop,
    }

    /// A check asked by the user, who is waiting to know how it went.
    struct Check {
        waiting: Vec<String>,
        news: bool,
        failed: Vec<String>,
        until: Instant,
    }

    /// What the daemon does, in one place: the icon, the menu and D-Bus only ask.
    struct Service {
        watchers: Arc<idle::Watchers>,
        sink: Arc<dyn idle::Sink>,
        paused: bool,
        check: Option<Check>,
    }

    fn lock(service: &Mutex<Service>) -> std::sync::MutexGuard<'_, Service> {
        service.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// how long a check may take before the accounts that did not answer count as failed
    const CHECK_TIMEOUT: Duration = Duration::from_secs(45);

    fn account_names() -> Vec<(String, String)> {
        config::load().accounts.into_iter().map(|a| (a.id, if a.name.trim().is_empty() { a.email } else { a.name })).collect()
    }

    impl Service {
        fn status(&self) -> tray::Status {
            tray::Status::of(self.paused, self.check.is_some(), &account_names(), &self.watchers.health_snapshot())
        }

        /// The configuration on disk changed.
        fn reload(&self) {
            config::reload();
            oauth::reload_clients();
            if !self.paused {
                self.watchers.sync(self.sink.clone());
            }
        }

        fn restart_account(&self, id: &str) {
            config::reload();
            oauth::reload_clients();
            oauth::invalidate(id);
            if !self.paused {
                self.watchers.restart(self.sink.clone(), id);
            }
        }

        /// Returns the accounts nobody watches from now on.
        fn pause(&mut self) -> Vec<String> {
            self.paused = true;
            self.check = None;
            self.watchers.stop_all();
            account_names().into_iter().map(|(id, _)| id).collect()
        }

        fn resume(&mut self) {
            if std::mem::take(&mut self.paused) {
                self.reload();
            }
        }

        /// Everything again from the start, in the same process: no moment
        /// without the icon, and systemd does not take it for a crash.
        fn restart(&mut self) {
            self.watchers.stop_all();
            self.check = None;
            self.paused = false;
            self.reload();
        }

        fn check(&mut self) {
            if self.paused || self.check.is_some() {
                return;
            }
            let waiting: Vec<String> = account_names().into_iter().map(|(id, _)| id).collect();
            if !waiting.is_empty() {
                self.check = Some(Check { waiting, news: false, failed: vec![], until: Instant::now() + CHECK_TIMEOUT });
                self.watchers.reconnect_all();
            }
        }

        /// An account answered (`Some`), or time passed (`None`): says how the check went, once it is over.
        fn checked(&mut self, answer: Option<(&str, bool)>) {
            let Some(c) = self.check.as_mut() else { return };
            if let Some((id, ok)) = answer
                && let Some(i) = c.waiting.iter().position(|x| x == id)
            {
                let id = c.waiting.remove(i);
                if !ok {
                    c.failed.push(id);
                }
            }
            if Instant::now() >= c.until {
                c.failed.append(&mut c.waiting);
            }
            if !c.waiting.is_empty() {
                return;
            }
            let Some(c) = self.check.take() else { return };
            let failed: Vec<String> = account_names().into_iter().filter(|(id, _)| c.failed.contains(id)).map(|(_, name)| name).collect();
            // asked for by the user: answered also with the notifications off
            let (title, target) = if !failed.is_empty() {
                (tr!("Could not check for new mail"), "settings")
            } else if !c.news {
                (tr!("No new messages"), "inbox")
            } else if !config::load().notifications {
                (tr!("There is new mail"), "inbox")
            } else {
                return; // the new messages have their own notifications
            };
            if let Some(id) = desktop::notify(&title, &failed.join(", ")) {
                self.sink.notified(id, target.into());
            }
        }

        /// How long the main loop may sleep, in milliseconds; -1: until something happens.
        fn patience(&self) -> c_int {
            self.check.as_ref().map_or(-1, |c| c.until.saturating_duration_since(Instant::now()).as_millis() as c_int + 1)
        }
    }

    struct WakeSender {
        tx: mpsc::Sender<DaemonEvent>,
        wake: Mutex<UnixStream>,
    }

    impl WakeSender {
        fn push(&self, ev: DaemonEvent) {
            let _ = self.tx.send(ev);
            if let Ok(mut w) = self.wake.lock() {
                let _ = w.write_all(b"E");
            }
        }
    }

    struct DaemonSink {
        events: Arc<WakeSender>,
    }

    impl idle::Sink for DaemonSink {
        fn changed(&self, account: &str) {
            self.events.push(DaemonEvent::Changed(account.to_string()));
        }

        fn health(&self, account: &str, ok: bool) {
            self.events.push(DaemonEvent::Health(account.to_string(), ok));
        }

        fn notified(&self, id: u32, target: String) {
            self.events.push(DaemonEvent::Notified(id, target));
        }
    }

    pub fn run_daemon() -> Result<(), String> {
        let mut ch = Channel::get_private(BusType::Session)
            .map_err(|e| tr!("Could not connect to the D-Bus session bus: {0}", e))?;
        ch.set_watch_enabled(true);
        let conn = Connection::from(ch);

        let reply = conn
            .request_name(DAEMON_BUS_NAME, false, false, true)
            .map_err(|e| tr!("Could not register the background daemon on D-Bus: {0}", e))?;
        if !matches!(reply, RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) {
            eprintln!("{}", tr!("Yatagarasu mail daemon is already running."));
            return Ok(());
        }

        let (mut wake_rd, wake_wr) = UnixStream::pair().map_err(|e| e.to_string())?;
        wake_rd.set_nonblocking(true).map_err(|e| e.to_string())?;
        wake_wr.set_nonblocking(true).map_err(|e| e.to_string())?;
        let wake_sig_fd = wake_wr.as_raw_fd();
        SIGNAL_WAKE_FD.store(wake_sig_fd, Ordering::SeqCst);
        unsafe {
            signal(SIGTERM, on_posix_signal);
            signal(SIGINT, on_posix_signal);
            signal(SIGHUP, on_posix_signal);
        }

        let (ev_tx, ev_rx) = mpsc::channel::<DaemonEvent>();
        let events = Arc::new(WakeSender { tx: ev_tx, wake: Mutex::new(wake_wr) });
        let sink: Arc<dyn idle::Sink> = Arc::new(DaemonSink { events: events.clone() });
        let service = Arc::new(Mutex::new(Service { watchers: Arc::default(), sink, paused: false, check: None }));
        let notified_ids: Notified = Arc::default();
        let quit = Arc::new(AtomicBool::new(false));

        // D-Bus methods exposed on /com/yatagarasu/Daemon
        {
            let service = service.clone();
            let events = events.clone();
            let quit = quit.clone();
            let rule = MatchRule::new_method_call()
                .with_path(DAEMON_PATH)
                .with_interface(DAEMON_IFACE);
            conn.start_receive(
                rule,
                Box::new(move |msg: Message, c: &Connection| {
                    let member = msg.member().map(|m| m.to_string()).unwrap_or_default();
                    let reply = match member.as_str() {
                        "Reload" => {
                            lock(&service).reload();
                            events.push(DaemonEvent::Tick);
                            msg.method_return()
                        }
                        "Restart" => match msg.read1::<String>() {
                            Ok(id) if !id.is_empty() => {
                                lock(&service).restart_account(&id);
                                events.push(DaemonEvent::Tick);
                                msg.method_return()
                            }
                            _ => msg.error(&"org.freedesktop.DBus.Error.InvalidArgs".into(), c"Missing account id"),
                        },
                        "Status" => {
                            let snap = lock(&service).watchers.health_snapshot();
                            msg.method_return().append1(snap)
                        }
                        "State" => {
                            let status = lock(&service).status();
                            msg.method_return().append2(status.state.id(), status.text())
                        }
                        // the choices of the tray, for the settings of the window
                        "Pause" | "Resume" => {
                            let action = if member == "Pause" { tray::Action::Pause } else { tray::Action::Resume };
                            events.push(DaemonEvent::Do(action, String::new()));
                            msg.method_return()
                        }
                        "Quit" => {
                            quit.store(true, Ordering::SeqCst);
                            msg.method_return()
                        }
                        _ => msg.error(&"org.freedesktop.DBus.Error.UnknownMethod".into(), c"Unknown method"),
                    };
                    let _ = c.send(reply);
                    true
                }),
            );
        }

        // Clickable notifications
        on_notification_click(&conn, notified_ids.clone(), |target, token| {
            std::thread::spawn(move || open_window(&target, &token));
        });

        // Wake from suspend (`org.freedesktop.login1.Manager.PrepareForSleep`)
        let sleep_stop = spawn_sleep_watcher(events.clone());

        // Start IDLE watchers for all configured accounts
        lock(&service).reload();

        // The icon in the tray. Its choices are events like the others.
        let icon = {
            let events = events.clone();
            tray::Tray::start(&conn, lock(&service).status(), move |action, token| events.push(DaemonEvent::Do(action, token)))
        };
        if !tray::available(&conn) {
            eprintln!("{}", tr!("This desktop has no system tray: the icon will appear if one starts."));
        }

        // Zero-wakeup main loop: sleeps in kernel poll() until D-Bus or wakeup pipe fires.
        let signal = |name: &'static str| Message::signal(&DAEMON_PATH.into(), &DAEMON_IFACE.into(), &name.into());
        let mut shown = lock(&service).status();
        icon.update(&conn, shown.clone());
        let mut buf = [0u8; 64];
        while !quit.load(Ordering::SeqCst) {
            while conn.process(Duration::ZERO).unwrap_or(false) {
                if quit.load(Ordering::SeqCst) {
                    break;
                }
            }
            conn.channel().flush();
            if quit.load(Ordering::SeqCst) || !conn.channel().is_connected() {
                break;
            }

            let w = conn.channel().watch();
            let mut dbus_events: c_short = 0;
            if w.read {
                dbus_events |= POLLIN;
            }
            if w.write {
                dbus_events |= POLLOUT;
            }
            let mut fds = [
                PollFd { fd: w.fd, events: dbus_events, revents: 0 },
                PollFd { fd: wake_rd.as_raw_fd(), events: POLLIN, revents: 0 },
            ];
            let rc = unsafe { poll(fds.as_mut_ptr(), 2, lock(&service).patience()) };
            if rc < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }

            if (fds[1].revents & POLLIN) != 0 {
                let mut do_reload = false;
                loop {
                    match wake_rd.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            for &b in &buf[..n] {
                                match b {
                                    b'Q' => quit.store(true, Ordering::SeqCst),
                                    b'R' => do_reload = true,
                                    _ => {}
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => break,
                    }
                }
                if do_reload && !quit.load(Ordering::SeqCst) {
                    lock(&service).reload();
                }
                for ev in ev_rx.try_iter() {
                    match ev {
                        DaemonEvent::Changed(account) => {
                            if let Some(c) = lock(&service).check.as_mut() {
                                c.news = true;
                            }
                            let msg = Message::signal(&DAEMON_PATH.into(), &DAEMON_IFACE.into(), &"MailChanged".into())
                                .append1(account);
                            let _ = conn.send(msg);
                        }
                        DaemonEvent::Health(account, ok) => {
                            lock(&service).checked(Some((&account, ok)));
                            let msg = Message::signal(&DAEMON_PATH.into(), &DAEMON_IFACE.into(), &"IdleHealth".into())
                                .append2(account, ok);
                            let _ = conn.send(msg);
                        }
                        DaemonEvent::Notified(id, target) => remember_notification(&notified_ids, id, target),
                        DaemonEvent::Resume => lock(&service).watchers.reconnect_all(),
                        DaemonEvent::Tick => {}
                        DaemonEvent::Do(action, token) => match action {
                            tray::Action::Show(target) => {
                                std::thread::spawn(move || open_window(target, &token));
                            }
                            tray::Action::Check => {
                                lock(&service).check();
                                // an open window looks at its other folders too
                                std::thread::spawn(|| call_app("Refresh", ()));
                            }
                            tray::Action::Pause => {
                                for account in lock(&service).pause() {
                                    let _ = conn.send(signal("IdleHealth").append2(account, false));
                                }
                            }
                            tray::Action::Resume => lock(&service).resume(),
                            tray::Action::Restart => lock(&service).restart(),
                            tray::Action::Quit => {
                                let events = events.clone();
                                std::thread::spawn(move || {
                                    // an open window closes first: it may have a message being written, and it
                                    // stops the daemon itself once it may
                                    if !call_app("Quit", (token,)) {
                                        events.push(DaemonEvent::Stop);
                                    }
                                });
                            }
                        },
                        DaemonEvent::Stop => quit.store(true, Ordering::SeqCst),
                    }
                }
            }
            lock(&service).checked(None);
            let status = lock(&service).status();
            if status != shown {
                icon.update(&conn, status.clone());
                let _ = conn.send(signal("StateChanged").append1(status.state.id()));
                shown = status;
            }
            conn.channel().flush();
        }

        // on purpose: an open window does not take it for a crash
        let _ = conn.send(signal("Stopping"));
        icon.stop(&conn);

        SIGNAL_WAKE_FD.store(-1, Ordering::SeqCst);
        if let Some(mut stop_wr) = sleep_stop {
            let _ = stop_wr.write_all(b"Q");
        }
        lock(&service).watchers.stop_all();
        conn.channel().flush();
        let _ = conn.release_name(DAEMON_BUS_NAME);
        Ok(())
    }

    /// Watches `org.freedesktop.login1.Manager.PrepareForSleep` on the system bus
    /// so IDLE sockets reconnect immediately after laptop suspend/resume.
    fn spawn_sleep_watcher(events: Arc<WakeSender>) -> Option<UnixStream> {
        let (mut stop_rd, stop_wr) = UnixStream::pair().ok()?;
        let _ = stop_rd.set_nonblocking(true);
        let _ = stop_wr.set_nonblocking(true);
        std::thread::Builder::new()
            .name("daemon-sleep".into())
            .spawn(move || {
                let Ok(mut ch) = Channel::get_private(BusType::System) else { return };
                ch.set_watch_enabled(true);
                let conn = Connection::from(ch);
                let rule = MatchRule::new_signal("org.freedesktop.login1.Manager", "PrepareForSleep")
                    .with_sender("org.freedesktop.login1")
                    .with_path("/org/freedesktop/login1");
                if conn
                    .add_match(rule, move |(going_to_sleep,): (bool,), _: &Connection, _: &Message| {
                        if !going_to_sleep {
                            events.push(DaemonEvent::Resume);
                        }
                        true
                    })
                    .is_err()
                {
                    return;
                }
                let mut sink_buf = [0u8; 8];
                loop {
                    while conn.process(Duration::ZERO).unwrap_or(false) {}
                    if !conn.channel().is_connected() {
                        break;
                    }
                    let w = conn.channel().watch();
                    let mut dbus_events: c_short = 0;
                    if w.read {
                        dbus_events |= POLLIN;
                    }
                    if w.write {
                        dbus_events |= POLLOUT;
                    }
                    let mut fds = [
                        PollFd { fd: w.fd, events: dbus_events, revents: 0 },
                        PollFd { fd: stop_rd.as_raw_fd(), events: POLLIN, revents: 0 },
                    ];
                    let rc = unsafe { poll(fds.as_mut_ptr(), 2, -1) };
                    if rc < 0 {
                        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        break;
                    }
                    if (fds[1].revents & POLLIN) != 0 {
                        let _ = stop_rd.read(&mut sink_buf);
                        break;
                    }
                }
            })
            .ok()?;
        Some(stop_wr)
    }

    /// Asks something to the open window; false if there is none.
    fn call_app<A: dbus::arg::AppendAll>(method: &str, args: A) -> bool {
        Connection::new_session().ok().is_some_and(|c| {
            let proxy = c.with_proxy(APP_BUS_NAME, APP_PATH, DBUS_CALL_TIMEOUT);
            proxy.method_call::<(), _, _, _>(APP_IFACE, method, args).is_ok()
        })
    }

    /// Brings the open window to the front and shows `target` in it, or opens one.
    fn open_window(target: &str, token: &str) {
        // one at a time: two quick clicks must not open two windows
        static OPENING: Mutex<()> = Mutex::new(());
        let _one = OPENING.lock().unwrap_or_else(|p| p.into_inner());
        if call_app("Show", (target, token)) {
            return;
        }
        if let Err(e) = desktop::launch_app(target, token) {
            desktop::notify("Yatagarasu", &e);
            return;
        }
        let Ok(c) = Connection::new_session() else { return };
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && !name_has_owner(&c, APP_BUS_NAME) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    // ---------- GUI D-Bus bridge ----------

    pub fn start_gui_bridge(app: AppHandle) {
        std::thread::Builder::new()
            .name("dbus-bridge".into())
            .spawn(move || {
                let Ok(conn) = Connection::new_session() else {
                    app.state::<idle::Watchers>().sync(tauri_sink(&app));
                    return;
                };

                // Claim com.yatagarasu.App so clicking a notification activates this window.
                let _ = conn.request_name(APP_BUS_NAME, false, false, true);
                {
                    let app = app.clone();
                    let rule = MatchRule::new_method_call()
                        .with_path(APP_PATH)
                        .with_interface(APP_IFACE);
                    conn.start_receive(
                        rule,
                        Box::new(move |msg: Message, c: &Connection| {
                            let member = msg.member().map(|m| m.to_string()).unwrap_or_default();
                            let reply = match member.as_str() {
                                // from the tray and the notifications of the daemon
                                "Show" => {
                                    let (target, token) = msg.get2::<String, String>();
                                    show(&app, &target.unwrap_or_default(), token.unwrap_or_default());
                                    msg.method_return()
                                }
                                // from a daemon of an earlier version
                                "Activate" => {
                                    show(&app, "", String::new());
                                    msg.method_return()
                                }
                                "Refresh" => {
                                    let _ = app.emit("app://show", "refresh");
                                    msg.method_return()
                                }
                                // the page answers: something may be being written there
                                "Quit" => {
                                    focus_main_window(&app, msg.get1::<String>().unwrap_or_default());
                                    let _ = app.emit("app://quit", ());
                                    msg.method_return()
                                }
                                _ => msg.error(&"org.freedesktop.DBus.Error.UnknownMethod".into(), c"Unknown method"),
                            };
                            let _ = c.send(reply);
                            true
                        }),
                    );
                }

                // Forward daemon MailChanged / IdleHealth signals to the webview.
                {
                    let app = app.clone();
                    let rule = MatchRule::new_signal(DAEMON_IFACE, "MailChanged")
                        .with_sender(DAEMON_BUS_NAME)
                        .with_path(DAEMON_PATH);
                    let _ = conn.add_match(rule, move |(account,): (String,), _: &Connection, _: &Message| {
                        let _ = app.emit("mail://changed", ChangedPayload { account });
                        true
                    });
                }
                {
                    let app = app.clone();
                    let rule = MatchRule::new_signal(DAEMON_IFACE, "IdleHealth")
                        .with_sender(DAEMON_BUS_NAME)
                        .with_path(DAEMON_PATH);
                    let _ = conn.add_match(rule, move |(account, ok): (String, bool), _: &Connection, _: &Message| {
                        let _ = app.emit("mail://idle", HealthPayload { account, ok });
                        true
                    });
                }

                // What the daemon is doing now, for the settings; and whether it is leaving on purpose.
                let leaving = Arc::new(AtomicBool::new(false));
                {
                    let app = app.clone();
                    let rule = MatchRule::new_signal(DAEMON_IFACE, "StateChanged")
                        .with_sender(DAEMON_BUS_NAME)
                        .with_path(DAEMON_PATH);
                    let _ = conn.add_match(rule, move |_: (String,), _: &Connection, _: &Message| {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let _ = app.emit("daemon://status", status());
                        });
                        true
                    });
                }
                {
                    let leaving = leaving.clone();
                    let rule = MatchRule::new_signal(DAEMON_IFACE, "Stopping")
                        .with_sender(DAEMON_BUS_NAME)
                        .with_path(DAEMON_PATH);
                    let _ = conn.add_match(rule, move |_: (), _: &Connection, _: &Message| {
                        leaving.store(true, Ordering::SeqCst);
                        true
                    });
                }

                // Clickable notifications sent directly by the GUI when the daemon is off.
                {
                    let app = app.clone();
                    on_notification_click(&conn, local_notified(), move |target, token| show(&app, &target, token));
                }

                // Watch daemon appearing/disappearing on D-Bus (broker filters by arg0).
                let match_str = format!(
                    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{DAEMON_BUS_NAME}'"
                );
                if conn.add_match_no_cb(&match_str).is_ok() {
                    let app = app.clone();
                    let rule = MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
                        .with_sender("org.freedesktop.DBus");
                    conn.start_receive(
                        rule,
                        Box::new(move |msg: Message, _: &Connection| {
                            let Ok((name, _old, new_owner)) = msg.read3::<String, String, String>() else {
                                return true;
                            };
                            if name != DAEMON_BUS_NAME {
                                return true;
                            }
                            if !new_owner.is_empty() {
                                // Daemon came online: hand off IDLE completely so there are no duplicates.
                                leaving.store(false, Ordering::SeqCst);
                                app.state::<idle::Watchers>().stop_all();
                                let app2 = app.clone();
                                std::thread::spawn(move || {
                                    super::emit_initial_health(&app2);
                                    let _ = app2.emit("daemon://status", status());
                                });
                            } else {
                                // Daemon stopped: transparently resume local IDLE watchers.
                                app.state::<idle::Watchers>().sync(tauri_sink(&app));
                                let app2 = app.clone();
                                let crashed = !leaving.swap(false, Ordering::SeqCst);
                                std::thread::spawn(move || {
                                    let _ = app2.emit("daemon://status", status());
                                    if crashed {
                                        tell_if_it_stays_down();
                                    }
                                });
                            }
                            true
                        }),
                    );
                }

                // Initial ownership check: only run local IDLE if the daemon is not running.
                if name_has_owner(&conn, DAEMON_BUS_NAME) {
                    let app2 = app.clone();
                    std::thread::spawn(move || super::emit_initial_health(&app2));
                } else {
                    app.state::<idle::Watchers>().sync(tauri_sink(&app));
                    // enabled but not there (stopped from the tray, or it crashed): opening the app starts it
                    std::thread::spawn(|| {
                        if let Err(e) = start_if_enabled() {
                            eprintln!("{e}");
                        }
                    });
                }

                while conn.process(Duration::from_secs(3600)).is_ok() && conn.channel().is_connected() {}
            })
            .ok();
    }

    /// systemd starts a daemon that crashed again after 5 seconds: only one that does not come back is news.
    fn tell_if_it_stays_down() {
        if !wait_until_running(true, Duration::from_secs(9)) && status().enabled && config::load().alerts
            && let Some(id) = desktop::notify(
                &tr!("The background mail daemon stopped unexpectedly"),
                &tr!("New mail is announced only while this window is open. You can start it again in the settings."),
            )
        {
            remember_notification(&local_notified(), id, "settings".into());
        }
    }

    fn show(app: &AppHandle, target: &str, token: String) {
        focus_main_window(app, token);
        if !target.is_empty() {
            let _ = app.emit("app://show", target);
        }
    }

    /// `token`: from the click in the tray. Without one a Wayland compositor may only mark the window as urgent.
    fn focus_main_window(app: &AppHandle, token: String) {
        let Some(win) = app.get_webview_window("main") else { return };
        let _ = win.unminimize();
        let _ = win.show();
        if token.is_empty() {
            let _ = win.set_focus();
            return;
        }
        let w = win.clone();
        let _ = win.run_on_main_thread(move || {
            use gtk::prelude::GtkWindowExt;
            if let Ok(gtk) = w.gtk_window() {
                gtk.set_startup_id(&token);
            }
            let _ = w.set_focus();
        });
    }

    // ---------- D-Bus client helpers ----------

    fn name_has_owner(conn: &Connection, name: &str) -> bool {
        let proxy = conn.with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", DBUS_CALL_TIMEOUT);
        proxy
            .method_call::<(bool,), _, _, _>("org.freedesktop.DBus", "NameHasOwner", (name,))
            .map(|(v,)| v)
            .unwrap_or(false)
    }

    pub fn is_running() -> bool {
        Connection::new_session()
            .ok()
            .is_some_and(|c| name_has_owner(&c, DAEMON_BUS_NAME))
    }

    pub fn call_reload() -> bool {
        Connection::new_session().ok().is_some_and(|c| {
            let proxy = c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT);
            proxy.method_call::<(), _, _, _>(DAEMON_IFACE, "Reload", ()).is_ok()
        })
    }

    pub fn call_restart(account_id: &str) -> bool {
        Connection::new_session().ok().is_some_and(|c| {
            let proxy = c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT);
            proxy
                .method_call::<(), _, _, _>(DAEMON_IFACE, "Restart", (account_id,))
                .is_ok()
        })
    }

    pub fn daemon_health() -> Option<Vec<(String, bool)>> {
        let c = Connection::new_session().ok()?;
        let proxy = c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT);
        proxy
            .method_call::<(Vec<(String, bool)>,), _, _, _>(DAEMON_IFACE, "Status", ())
            .ok()
            .map(|(v,)| v)
    }

    /// What the daemon says of itself: state and words.
    fn daemon_state(c: &Connection) -> Option<(String, String)> {
        c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT).method_call(DAEMON_IFACE, "State", ()).ok()
    }

    pub fn set_paused(paused: bool) -> Result<DaemonStatus, String> {
        let c = Connection::new_session().map_err(|e| tr!("Could not connect to the D-Bus session bus: {0}", e))?;
        c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT)
            .method_call::<(), _, _, _>(DAEMON_IFACE, if paused { "Pause" } else { "Resume" }, ())
            .map_err(|_| tr!("The background daemon did not respond on D-Bus"))?;
        Ok(status())
    }

    pub fn quit() {
        if is_running() {
            let _ = call_quit();
            wait_until_running(false, Duration::from_secs(3));
        }
    }

    fn call_quit() -> bool {
        Connection::new_session().ok().is_some_and(|c| {
            let proxy = c.with_proxy(DAEMON_BUS_NAME, DAEMON_PATH, DBUS_CALL_TIMEOUT);
            proxy.method_call::<(), _, _, _>(DAEMON_IFACE, "Quit", ()).is_ok()
        })
    }

    fn wait_until_running(expected: bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if is_running() == expected {
                return true;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        is_running() == expected
    }

    // ---------- systemd --user & XDG autostart management ----------

    fn xdg_config_home() -> Result<PathBuf, String> {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .ok_or_else(|| tr!("Cannot determine the configuration folder"))
    }

    fn systemd_unit_path() -> Result<PathBuf, String> {
        Ok(xdg_config_home()?.join("systemd").join("user").join(SERVICE_NAME))
    }

    fn autostart_path() -> Result<PathBuf, String> {
        Ok(xdg_config_home()?.join("autostart").join(AUTOSTART_NAME))
    }

    fn has_systemd_user() -> bool {
        if !Path::new("/run/systemd/system").exists() {
            return false;
        }
        Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn systemctl(args: &[&str]) -> Result<(), String> {
        let out = Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| tr!("Could not run systemctl: {0}", e))?;
        if out.status.success() {
            return Ok(());
        }
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let detail = if msg.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            msg
        };
        Err(if detail.is_empty() {
            tr!("systemctl failed with status {0}", out.status)
        } else {
            detail
        })
    }

    fn is_systemd_enabled() -> bool {
        let Ok(path) = systemd_unit_path() else { return false };
        if !path.is_file() {
            return false;
        }
        Command::new("systemctl")
            .args(["--user", "is-enabled", "--quiet", SERVICE_NAME])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn is_systemd_active() -> bool {
        Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", SERVICE_NAME])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Quotes an executable path for systemd `ExecStart=` (`systemd.syntax(7)`).
    pub(crate) fn quote_systemd(path: &Path) -> Result<String, String> {
        let raw = path.to_string_lossy();
        if raw.is_empty() || raw.chars().any(|c| matches!(c, '\0' | '\n' | '\r')) {
            return Err(tr!("Invalid executable path"));
        }
        let mut out = String::with_capacity(raw.len() + 2);
        out.push('"');
        for c in raw.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        out.push('"');
        Ok(out)
    }

    /// Quotes an executable path for a freedesktop `.desktop` `Exec=` key.
    pub(crate) fn quote_desktop(path: &Path) -> Result<String, String> {
        let raw = path.to_string_lossy();
        if raw.is_empty() || raw.chars().any(|c| matches!(c, '\0' | '\n' | '\r')) {
            return Err(tr!("Invalid executable path"));
        }
        let mut out = String::with_capacity(raw.len() + 2);
        out.push('"');
        for c in raw.chars() {
            match c {
                '\\' => out.push_str("\\\\\\\\"),
                '"' => out.push_str("\\\\\\\""),
                '$' => out.push_str("\\\\$"),
                '`' => out.push_str("\\\\`"),
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        out.push('"');
        Ok(out)
    }

    pub(crate) fn render_systemd_unit(exe: &Path) -> Result<String, String> {
        let quoted = quote_systemd(exe)?;
        Ok(format!(
            "[Unit]\n\
             Description=Yatagarasu incoming mail daemon\n\
             After=network-online.target graphical-session.target\n\
             \n\
             [Service]\n\
             Type=dbus\n\
             BusName={DAEMON_BUS_NAME}\n\
             ExecStart={quoted} --daemon\n\
             Restart=on-failure\n\
             RestartSec=5\n\
             \n\
             [Install]\n\
             WantedBy=default.target\n"
        ))
    }

    pub(crate) fn render_autostart_entry(exe: &Path) -> Result<String, String> {
        let quoted = quote_desktop(exe)?;
        Ok(format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Yatagarasu Mail Daemon\n\
             Comment=Background incoming mail notifications for Yatagarasu\n\
             Exec={quoted} --daemon\n\
             Icon=yatagarasu\n\
             Terminal=false\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n"
        ))
    }

    fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
        let parent = path.parent().ok_or_else(|| tr!("Invalid path"))?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("unit");
        let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })
    }

    pub fn status() -> DaemonStatus {
        let bus = Connection::new_session().ok();
        let running = bus.as_ref().is_some_and(|c| name_has_owner(c, DAEMON_BUS_NAME));
        let tray = bus.as_ref().is_some_and(tray::available);
        // a daemon of an earlier version does not say
        let said = || bus.as_ref().and_then(daemon_state).unwrap_or(("running".into(), String::new()));
        let (state, detail) = if running { said() } else { ("stopped".into(), String::new()) };
        let (backend, enabled) = if has_systemd_user() { ("systemd", is_systemd_enabled()) } else { ("autostart", autostart_path().ok().is_some_and(|p| p.is_file())) };
        DaemonStatus { backend, enabled, running, state, detail, tray }
    }

    fn start_if_enabled() -> Result<(), String> {
        let st = status();
        if !st.enabled || st.running {
            return Ok(());
        }
        if st.backend == "systemd" { systemctl(&["start", SERVICE_NAME]) } else { spawn_daemon(&desktop::current_executable()?) }
    }

    fn spawn_daemon(exe: &Path) -> Result<(), String> {
        let mut child = Command::new(exe)
            .arg("--daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| tr!("Could not start the background daemon: {0}", e))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    pub fn set_enabled(enabled: bool) -> Result<DaemonStatus, String> {
        let systemd = has_systemd_user();
        if enabled {
            let exe = desktop::current_executable()?;
            if systemd {
                let unit = render_systemd_unit(&exe)?;
                write_file_atomic(&systemd_unit_path()?, &unit)?;
                if let Ok(auto) = autostart_path() {
                    let _ = fs::remove_file(auto);
                }
                systemctl(&["daemon-reload"])?;
                if is_systemd_active() {
                    systemctl(&["enable", SERVICE_NAME])?;
                    systemctl(&["restart", SERVICE_NAME])?;
                } else {
                    // If a manually-started daemon owns the bus name, stop it first
                    // so systemd can cleanly own `BusName=com.yatagarasu.Daemon`.
                    if is_running() {
                        let _ = call_quit();
                        let _ = wait_until_running(false, Duration::from_secs(3));
                    }
                    systemctl(&["enable", "--now", SERVICE_NAME])?;
                }
            } else {
                let entry = render_autostart_entry(&exe)?;
                write_file_atomic(&autostart_path()?, &entry)?;
                if !is_running() {
                    spawn_daemon(&exe)?;
                    if !wait_until_running(true, Duration::from_secs(4)) {
                        return Err(tr!("The background daemon did not respond on D-Bus"));
                    }
                }
            }
        } else {
            if systemd {
                let _ = systemctl(&["disable", "--now", SERVICE_NAME]);
                if let Ok(unit) = systemd_unit_path() {
                    let _ = fs::remove_file(unit);
                }
                let _ = systemctl(&["daemon-reload"]);
            }
            if let Ok(auto) = autostart_path() {
                let _ = fs::remove_file(auto);
            }
            if is_running() {
                let _ = call_quit();
                let _ = wait_until_running(false, Duration::from_secs(3));
            }
        }
        Ok(status())
    }

    pub fn refresh_after_update() {
        let st = status();
        if !st.enabled {
            return;
        }
        if st.backend == "systemd" {
            if let Ok(exe) = desktop::current_executable()
                && let Ok(unit) = render_systemd_unit(&exe)
                && let Ok(path) = systemd_unit_path()
            {
                let _ = write_file_atomic(&path, &unit);
                let _ = systemctl(&["daemon-reload"]);
            }
            let _ = systemctl(&["restart", SERVICE_NAME]);
        } else if st.backend == "autostart" && st.running {
            let _ = call_quit();
            let _ = wait_until_running(false, Duration::from_secs(2));
            if let Ok(exe) = desktop::current_executable() {
                let _ = spawn_daemon(&exe);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn systemd_unit_escapes_spaces_quotes_and_percent() {
            let unit = render_systemd_unit(Path::new(r#"/opt/My Apps/yata%1"a\b"#)).unwrap();
            assert!(unit.contains(r#"ExecStart="/opt/My Apps/yata%%1\"a\\b" --daemon"#));
            assert!(unit.contains("Type=dbus"));
            assert!(unit.contains("BusName=com.yatagarasu.Daemon"));
            assert!(unit.contains("WantedBy=default.target"));
        }

        #[test]
        fn desktop_entry_escapes_special_chars() {
            let entry = render_autostart_entry(Path::new("/home/user/My Apps/Yatagarasu%1$x")).unwrap();
            assert!(entry.contains(r#"Exec="/home/user/My Apps/Yatagarasu%%1\\$x" --daemon"#));
            assert!(entry.contains("X-GNOME-Autostart-enabled=true"));
        }

        #[test]
        fn control_chars_in_exe_path_are_rejected() {
            assert!(quote_systemd(Path::new("/usr/bin/yata\nExecStart=/bin/evil")).is_err());
            assert!(quote_desktop(Path::new("/usr/bin/yata\r\nExec=/bin/evil")).is_err());
        }

        #[test]
        fn tracked_notification_ids_are_bounded_and_deduplicated() {
            let ids = Mutex::new(VecDeque::new());
            for i in 1..=(MAX_TRACKED_NOTIFICATIONS as u32 + 10) {
                remember_notification(&ids, i, format!("mail:a:{i}"));
            }
            remember_notification(&ids, 70, "again".into());
            assert_eq!(ids.lock().unwrap().len(), MAX_TRACKED_NOTIFICATIONS);
            assert_eq!(target_of(&ids, 1), None); // evicted
            assert_eq!(target_of(&ids, 70).as_deref(), Some("again"));
            assert_eq!(target_of(&ids, 70).as_deref(), Some("again")); // a history can be clicked twice
        }
    }
}
