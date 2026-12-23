//! The background daemon and its icon, tried for real: `yatagarasu --daemon` on
//! a D-Bus of its own, with a stand-in for the desktop (tray, notifications, and
//! the app's window) and a small mail server. Your session, your mail and a
//! daemon that is already running are not involved.
#![cfg(target_os = "linux")]

use dbus::{
    arg::{AppendAll, PropMap, ReadAll, RefArg, Variant},
    blocking::Connection,
    channel::{Channel, MatchingReceiver, Sender},
    message::MatchRule,
    Message,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

const DAEMON: (&str, &str, &str) = ("com.yatagarasu.Daemon", "/com/yatagarasu/Daemon", "com.yatagarasu.Daemon");
const MENU: &str = "com.canonical.dbusmenu";

/// What the desktop saw: a method called on it and its text arguments.
type Seen = (String, Vec<String>);

/// Something for the desktop to do on its connection.
type Order = Box<dyn FnOnce(&Connection) + Send>;

struct Desk {
    dir: PathBuf,
    address: String,
    bus: Child,
    daemon: Option<Child>,
    seen: mpsc::Receiver<Seen>,
    /// things for the desktop's own connection to do
    tell: mpsc::Sender<Order>,
    client: Connection,
    /// the connection that sent the last notification
    notifier: Arc<Mutex<String>>,
}

fn connect(address: &str) -> Connection {
    let mut channel = Channel::open_private(address).unwrap();
    channel.register().unwrap();
    Connection::from(channel)
}

impl Desk {
    /// None: `dbus-daemon` is not installed.
    fn new(name: &str) -> Option<Self> {
        let dir = std::env::temp_dir().join(format!("yata-tray-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join(".config/yatagarasu")).unwrap();
        fs::write(
            dir.join("bus.conf"),
            format!(
                "<busconfig><type>session</type><listen>unix:dir={}</listen><policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                dir.display()
            ),
        )
        .unwrap();
        // the daemon opens the window by running this instead
        let window = dir.join("window.sh");
        fs::write(&window, format!("#!/bin/sh\necho \"window $*\" >> '{}/opened'\n", dir.display())).unwrap();
        fs::set_permissions(&window, fs::Permissions::from_mode(0o755)).unwrap();
        let mut bus = match Command::new("dbus-daemon").arg(format!("--config-file={}", dir.join("bus.conf").display())).args(["--nofork", "--print-address"]).stdout(Stdio::piped()).spawn() {
            Ok(bus) => bus,
            Err(_) => {
                eprintln!("skipped: dbus-daemon is not installed");
                return None;
            }
        };
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let address = address.trim().to_string();
        let (tx, seen) = mpsc::channel::<Seen>();
        let (tell, orders) = mpsc::channel::<Order>();
        let desktop = connect(&address);
        let notifier = Arc::new(Mutex::new(String::new()));
        let sender = notifier.clone();
        std::thread::spawn(move || {
            let mut notifications = 0u32;
            desktop.start_receive(
                MatchRule::new_method_call(),
                Box::new(move |msg: Message, c: &Connection| {
                    let member = msg.member().unwrap().to_string();
                    let texts = msg.iter_init().filter_map(|a| a.as_str().map(str::to_string)).collect();
                    let mut reply = msg.method_return();
                    if member == "Notify" {
                        notifications += 1;
                        *sender.lock().unwrap() = msg.sender().unwrap().to_string();
                        reply = reply.append1(notifications);
                    }
                    let _ = c.send(reply);
                    tx.send((member, texts)).is_ok()
                }),
            );
            desktop.request_name("org.freedesktop.Notifications", false, false, true).unwrap();
            loop {
                match orders.recv_timeout(Duration::from_millis(5)) {
                    Ok(order) => order(&desktop),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(_) => {}
                }
                if desktop.process(Duration::from_millis(5)).is_err() {
                    break;
                }
            }
        });
        Some(Self { client: connect(&address), notifier, dir, address, bus, daemon: None, seen, tell })
    }

    fn own(&self, name: &'static str) {
        self.tell.send(Box::new(move |c| assert!(c.request_name(name, false, false, true).is_ok()))).unwrap();
        until(|| self.has(name).then_some(()));
    }

    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_yatagarasu"));
        // nothing of the real session gets in: no keyring, no systemd, no screen
        c.arg("--daemon")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.dir)
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("SSL_CERT_FILE", self.dir.join("cert.pem"))
            .env("APPIMAGE", self.dir.join("window.sh"))
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        c
    }

    fn start(&mut self) {
        self.daemon = Some(self.command().spawn().unwrap());
        until(|| self.has(DAEMON.0).then_some(()));
    }

    /// An account whose server is at this port of this computer, or none.
    fn account(&self, port: Option<u16>) {
        let accounts: Vec<_> = port
            .map(|port| {
                serde_json::json!({ "id": "acc1", "name": "Alex", "email": "alex@example.test", "username": "alex", "imapHost": "localhost", "imapPort": port, "imapSecurity": "tls",
                    "smtpHost": "localhost", "smtpPort": 465, "smtpSecurity": "tls", "fallbackPassword": "pass" })
            })
            .into_iter()
            .collect();
        fs::write(self.dir.join(".config/yatagarasu/config.json"), serde_json::json!({ "accounts": accounts }).to_string()).unwrap();
    }

    fn has(&self, name: &str) -> bool {
        let (yes,): (bool,) = self.ask(("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"), "NameHasOwner", (name,)).unwrap();
        yes
    }

    fn ask<A: AppendAll, R: ReadAll + 'static>(&self, (name, path, iface): (&str, &str, &str), method: &str, args: A) -> Result<R, dbus::Error> {
        self.client.with_proxy(name, path, Duration::from_secs(5)).method_call(iface, method, args)
    }

    fn state(&self) -> (String, String) {
        self.ask(DAEMON, "State", ()).unwrap()
    }

    fn becomes(&self, state: &str) {
        until(|| (self.state().0 == state).then_some(()));
    }

    fn icon(&self) -> String {
        format!("org.kde.StatusNotifierItem-{}-1", self.daemon.as_ref().unwrap().id())
    }

    /// The icon's picture and the words of its tooltip.
    fn shown(&self) -> (Vec<u8>, String) {
        let icon = self.icon();
        let (all,): (PropMap,) = self.ask((&icon, "/StatusNotifierItem", "org.freedesktop.DBus.Properties"), "GetAll", ("org.kde.StatusNotifierItem",)).unwrap();
        let mut bytes = vec![];
        fn walk(a: &dyn RefArg, bytes: &mut Vec<u8>, texts: &mut Vec<String>) {
            if let Some(b) = a.as_i64() {
                bytes.push(b as u8);
            } else if let Some(s) = a.as_str() {
                texts.push(s.into());
            } else if let Some(items) = a.as_iter() {
                items.for_each(|x| walk(x, bytes, texts));
            }
        }
        let mut words = vec![];
        walk(&all["IconPixmap"].0, &mut bytes, &mut vec![]);
        walk(&all["ToolTip"].0, &mut vec![], &mut words);
        (bytes, words.pop().unwrap())
    }

    /// The menu as the desktop reads it: id, label, enabled.
    fn menu(&self) -> Vec<(i32, String, bool)> {
        type Node = (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>);
        let icon = self.icon();
        let (_, root): (u32, Node) = self.ask((&icon, "/MenuBar", MENU), "GetLayout", (0i32, -1i32, Vec::<String>::new())).unwrap();
        let ids: Vec<i32> = root.2.iter().map(|v| v.0.as_iter().unwrap().next().unwrap().as_i64().unwrap() as i32).collect();
        let (all,): (Vec<(i32, PropMap)>,) = self.ask((&icon, "/MenuBar", MENU), "GetGroupProperties", (ids.clone(), Vec::<String>::new())).unwrap();
        assert_eq!(ids, all.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        all.iter()
            .filter(|(_, p)| p.contains_key("label"))
            .map(|(id, p)| (*id, p["label"].0.as_str().unwrap().to_string(), p["enabled"].0.as_i64() == Some(1)))
            .collect()
    }

    fn choose(&self, label: &str) {
        let (id, _, enabled) = self.menu().into_iter().find(|(_, l, _)| l == label).unwrap_or_else(|| panic!("no {label:?} in {:?}", self.menu()));
        assert!(enabled, "{label} is off");
        let icon = self.icon();
        let () = self.ask((&icon, "/MenuBar", MENU), "Event", (id, "clicked", Variant(0i32), 0u32)).unwrap();
    }

    /// Waits for the desktop to be called with this method, letting go of what comes before.
    fn sees(&self, method: &str) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            let (m, texts) = self.seen.recv_timeout(end.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("{method} never came"));
            if m == method {
                return texts;
            }
        }
    }

    fn leaves(&mut self) -> bool {
        let daemon = self.daemon.as_mut().unwrap();
        let status = until(|| daemon.try_wait().unwrap());
        status.success() && !self.has(DAEMON.0)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        for p in self.daemon.iter_mut().chain([&mut self.bus]) {
            let _ = p.kill();
            let _ = p.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(x) = f() {
            return x;
        }
        assert!(Instant::now() < end, "waited in vain");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An IMAP server with an empty Inbox, as much of it as the daemon uses. `mail`: a message arrives.
fn mail_server(dir: &Path, mail: Arc<AtomicBool>) -> Option<u16> {
    let (key, cert, p12) = (dir.join("key.pem"), dir.join("cert.pem"), dir.join("id.p12"));
    let openssl = |args: &[&str]| Command::new("openssl").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let [k, c, p] = [&key, &cert, &p12].map(|f| f.to_str().unwrap());
    if !openssl(&["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost", "-keyout", k, "-out", c])
        || !openssl(&["pkcs12", "-export", "-inkey", k, "-in", c, "-out", p, "-passout", "pass:x"])
    {
        eprintln!("skipped: openssl is not installed");
        return None;
    }
    let tls = native_tls::TlsAcceptor::new(native_tls::Identity::from_pkcs12(&fs::read(&p12).unwrap(), "x").unwrap()).unwrap();
    let listener = std::net::TcpListener::bind("localhost:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            let (tls, mail) = (tls.clone(), mail.clone());
            std::thread::spawn(move || {
                let Ok(mut s) = tls.accept(tcp) else { return };
                let _ = s.write_all(b"* OK ready\r\n");
                let mut announced = mail.load(Ordering::SeqCst);
                loop {
                    let mut line = Vec::new();
                    let mut b = [0u8];
                    while !line.ends_with(b"\r\n") {
                        if !matches!(s.read(&mut b), Ok(1)) {
                            return;
                        }
                        line.push(b[0]);
                    }
                    let line = String::from_utf8_lossy(&line).trim().to_string();
                    let (tag, rest) = line.split_once(' ').unwrap_or(("*", ""));
                    let up = rest.to_ascii_uppercase();
                    let there = mail.load(Ordering::SeqCst);
                    let answer = if up.starts_with("CAPABILITY") {
                        "* CAPABILITY IMAP4rev1 IDLE\r\n".to_string()
                    } else if up.starts_with("EXAMINE") {
                        format!("* {} EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT {}] ok\r\n", u8::from(there), if there { 43 } else { 42 })
                    } else if up.starts_with("UID FETCH") && up.contains("HEADER") {
                        let h = "From: Mara <mara@example.test>\r\nSubject: Lunch\r\n\r\n";
                        format!("* 1 FETCH (UID 42 BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{h})\r\n", h.len())
                    } else if up.starts_with("UID FETCH") && there {
                        "* 1 FETCH (UID 42 FLAGS ())\r\n".to_string()
                    } else if up.starts_with("IDLE") {
                        let _ = s.write_all(b"+ idling\r\n");
                        s.get_ref().set_read_timeout(Some(Duration::from_millis(50))).unwrap();
                        let mut done = Vec::new();
                        loop {
                            match s.read(&mut b) {
                                Ok(1) => done.push(b[0]),
                                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                                _ => return,
                            }
                            if done.ends_with(b"DONE\r\n") {
                                break;
                            }
                            if !announced && mail.load(Ordering::SeqCst) {
                                announced = true;
                                let _ = s.write_all(b"* 1 EXISTS\r\n");
                            }
                        }
                        s.get_ref().set_read_timeout(None).unwrap();
                        String::new()
                    } else {
                        String::new()
                    };
                    if s.write_all(format!("{answer}{tag} OK done\r\n").as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    Some(port)
}

#[test]
fn the_icon_comes_with_the_daemon_and_goes_with_it() {
    let Some(mut desk) = Desk::new("life") else { return };
    desk.account(None);
    // no tray yet, as at login: the daemon works without
    desk.start();
    desk.becomes("running");
    // one icon, once the tray is there; another one for a tray that starts again
    desk.own("org.kde.StatusNotifierWatcher");
    assert_eq!(desk.sees("RegisterStatusNotifierItem"), [desk.icon()]);
    desk.tell.send(Box::new(|c| assert!(c.release_name("org.kde.StatusNotifierWatcher").is_ok()))).unwrap();
    until(|| (!desk.has("org.kde.StatusNotifierWatcher")).then_some(()));
    desk.own("org.kde.StatusNotifierWatcher");
    assert_eq!(desk.sees("RegisterStatusNotifierItem"), [desk.icon()]);

    // a second daemon leaves at once, without an icon
    let second = desk.command().stderr(Stdio::null()).status().unwrap();
    assert!(second.success() && desk.has(DAEMON.0));
    assert!(desk.seen.recv_timeout(Duration::from_millis(300)).is_err());

    // pause and resume: the words, the picture, the menu and the daemon agree
    let (running, _) = desk.shown();
    desk.choose("Pause background mail");
    desk.becomes("paused");
    let (paused, words) = until(|| Some(desk.shown()).filter(|(_, w)| w.starts_with("Paused")));
    assert!(paused != running && !words.is_empty());
    assert!(desk.menu().iter().any(|(_, l, on)| l == "Resume background mail" && *on));
    assert!(desk.menu().iter().all(|(_, l, _)| l != "Pause background mail"));
    // a change of the settings does not end the pause
    let () = desk.ask(DAEMON, "Reload", ()).unwrap();
    assert_eq!(desk.state().0, "paused");
    desk.choose("Resume background mail");
    desk.becomes("running");
    let pid = desk.daemon.as_ref().unwrap().id();
    desk.choose("Restart background mail");
    desk.becomes("running");
    assert_eq!((desk.daemon.as_mut().unwrap().try_wait().unwrap(), desk.daemon.as_ref().unwrap().id()), (None, pid));

    // quitting ends the process, and the icon with it
    let icon = desk.icon();
    desk.choose("Quit and stop background mail");
    assert!(desk.leaves());
    assert!(!desk.has(&icon));

    // and so does a crash
    desk.start();
    assert_eq!(desk.sees("RegisterStatusNotifierItem"), [desk.icon()]);
    let icon = desk.icon();
    desk.daemon.as_mut().unwrap().kill().unwrap();
    until(|| (!desk.has(&icon) && !desk.has(DAEMON.0)).then_some(()));
}

#[test]
fn the_menu_opens_the_window_or_uses_the_one_that_is_open() {
    let Some(mut desk) = Desk::new("window") else { return };
    desk.account(None);
    desk.start();
    // closed: it is started, on what was asked; clicks in a hurry do not start a second one
    desk.choose("Calendar");
    let opened = desk.dir.join("opened");
    until(|| fs::read_to_string(&opened).ok().filter(|s| s.ends_with('\n')));
    desk.choose("Open Yatagarasu");
    // the window that has just started takes its name
    desk.own("com.yatagarasu.App");
    assert_eq!(desk.sees("Show"), ["", ""]);
    assert_eq!(fs::read_to_string(&opened).unwrap(), "window --show=calendar\n");

    // open: it is asked, with the token that lets it come to the front
    let icon = desk.icon();
    let item = (icon.as_str(), "/StatusNotifierItem", "org.kde.StatusNotifierItem");
    let () = desk.ask(item, "ProvideXdgActivationToken", ("token-1",)).unwrap();
    let () = desk.ask(item, "Activate", (0i32, 0i32)).unwrap();
    assert_eq!(desk.sees("Show"), ["", "token-1"]);
    for (label, target) in [("Inbox", "inbox"), ("Drafts", "drafts"), ("New message", "compose"), ("Settings", "settings")] {
        desk.choose(label);
        assert_eq!(desk.sees("Show"), [target, ""], "{label}");
    }

    // quitting asks the window first, which stops the daemon when it may
    desk.choose("Quit and stop background mail");
    desk.sees("Quit");
    std::thread::sleep(Duration::from_millis(200));
    assert!(desk.has(DAEMON.0));
    let () = desk.ask(DAEMON, "Quit", ()).unwrap();
    assert!(desk.leaves());
}

#[test]
fn the_state_is_the_one_of_the_mail_servers() {
    let Some(mut desk) = Desk::new("mail") else { return };
    // before the daemon: it reads the trusted certificates once
    let mail = Arc::new(AtomicBool::new(false));
    let Some(port) = mail_server(&desk.dir, mail.clone()) else { return };
    // a server that is not there
    let closed = std::net::TcpListener::bind("localhost:0").unwrap().local_addr().unwrap().port();
    desk.account(Some(closed));
    desk.start();
    desk.becomes("error");
    assert_eq!(until(|| Some(desk.shown().1).filter(|w| w.starts_with("Not"))), "Not connected: Alex");
    desk.choose("Check for new mail");
    assert_eq!(desk.sees("Notify")[2..4], ["Could not check for new mail", "Alex"]);

    // one that works
    desk.account(Some(port));
    let () = desk.ask(DAEMON, "Restart", ("acc1",)).unwrap();
    desk.becomes("running");
    desk.choose("Check for new mail");
    assert!(desk.menu().iter().any(|(_, l, on)| l == "Checking…" && !on));
    assert_eq!(desk.sees("Notify")[2], "No new messages");
    assert_eq!(desk.state().0, "running");

    // a message arrives: a click on its notification opens it
    std::thread::sleep(Duration::from_millis(300)); // back in IDLE
    mail.store(true, Ordering::SeqCst);
    assert_eq!(desk.sees("Notify")[2..4], ["Mara", "Lunch"]);
    desk.own("com.yatagarasu.App");
    std::thread::sleep(Duration::from_millis(200));
    desk.tell
        .send(Box::new(|c| {
            let clicked = Message::signal(&"/org/freedesktop/Notifications".into(), &"org.freedesktop.Notifications".into(), &"ActionInvoked".into());
            c.send(clicked.append2(3u32, "default")).unwrap();
        }))
        .unwrap();
    assert_eq!(desk.sees("Show"), ["mail:acc1:42", ""]);
    // also from the history, after its time is over, and with what lets the window come to the front
    // (Noctalia tells only who sent the notification, not everybody)
    let to = desk.notifier.lock().unwrap().clone();
    desk.tell
        .send(Box::new(move |c| {
            let signal = |name: &'static str| {
                let mut m = Message::signal(&"/org/freedesktop/Notifications".into(), &"org.freedesktop.Notifications".into(), &name.into());
                m.set_destination(Some(to.as_str().into()));
                m
            };
            c.send(signal("NotificationClosed").append2(3u32, 1u32)).unwrap();
            c.send(signal("ActivationToken").append2(3u32, "token-2")).unwrap();
            c.send(signal("ActionInvoked").append2(3u32, "default")).unwrap();
        }))
        .unwrap();
    assert_eq!(desk.sees("Show"), ["mail:acc1:42", "token-2"]);

    // while paused nothing is said
    desk.choose("Pause background mail");
    desk.becomes("paused");
    assert!(desk.menu().iter().any(|(_, l, on)| l == "Check for new mail" && !on));
}
