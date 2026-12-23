//! System notifications, and what a click on each one opens.
//!
//! On Linux they are sent and listened to on **one** connection: some desktops
//! (Noctalia) tell about a click only the connection that sent the notification,
//! others tell everybody. The one connection hears both.

/// Shows a notification. `target`: what a click opens (see src/lib/tray.ts).
/// Subject and sender come from emails, so from strangers: the text is data, but
/// notification servers interpret a subset of markup, which is neutralized.
pub fn send(title: &str, body: &str, target: &str) {
    #[cfg(target_os = "linux")]
    linux::send(title, body, target);
    #[cfg(not(target_os = "linux"))]
    let _ = (title, body, target);
}

#[cfg(target_os = "linux")]
pub use linux::on_click;

#[cfg(target_os = "linux")]
mod linux {
    use dbus::{
        arg::{PropMap, Variant},
        blocking::Connection,
        channel::{BusType, Channel, MatchingReceiver},
        message::MatchRule,
        Message,
    };
    use std::{
        collections::VecDeque,
        os::raw::{c_int, c_short, c_ulong},
        sync::{Arc, Mutex, MutexGuard, OnceLock},
        time::Duration,
    };

    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    /// how many notifications can still be clicked
    const KEPT: usize = 64;

    /// Notifications sent, and the token of the last click: it lets a window come to the front on
    /// Wayland, and arrives just before the click itself.
    #[derive(Default)]
    pub struct Clicks {
        targets: VecDeque<(u32, String)>,
        token: (u32, String),
    }

    impl Clicks {
        fn sent(&mut self, id: u32, target: &str) {
            self.targets.retain(|(x, _)| *x != id);
            if self.targets.len() >= KEPT {
                self.targets.pop_front();
            }
            self.targets.push_back((id, target.into()));
        }

        /// Kept also after a click, or when the notification closes: a desktop with a history
        /// closes it when its time is over, and lets it be clicked later.
        fn clicked(&mut self, id: u32, action: &str) -> Option<(String, String)> {
            let target = self.targets.iter().find(|(x, _)| *x == id && action == "default")?.1.clone();
            let (of, token) = std::mem::take(&mut self.token);
            Some((target, if of == id { token } else { String::new() }))
        }
    }

    static CLICKS: Mutex<Clicks> = Mutex::new(Clicks { targets: VecDeque::new(), token: (0, String::new()) });
    type Bus = Arc<Mutex<Connection>>;
    type OnClick = Box<dyn Fn(String, String) + Send + Sync>;
    static ON_CLICK: OnceLock<OnClick> = OnceLock::new();

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What to do with a click: the target, and the token (or an empty string). Once per process.
    pub fn on_click(open: impl Fn(String, String) + Send + Sync + 'static) {
        let _ = ON_CLICK.set(Box::new(open));
    }

    pub fn send(title: &str, body: &str, target: &str) {
        // one connection for the whole app, made again only if it drops
        static BUS: Mutex<Option<Bus>> = Mutex::new(None);
        let mut bus = lock(&BUS);
        if bus.as_ref().is_some_and(|b| show(&lock(b), title, body, target)) {
            return;
        }
        *bus = connect();
        if let Some(b) = bus.as_ref() {
            show(&lock(b), title, body, target);
        }
    }

    fn show(c: &Connection, title: &str, body: &str, target: &str) -> bool {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let hints = PropMap::from([
            ("desktop-entry".into(), Variant(Box::new("yatagarasu".to_string()) as Box<dyn dbus::arg::RefArg>)),
            ("category".into(), Variant(Box::new("email.arrived".to_string()))),
        ]);
        let actions = vec!["default", crate::i18n::t("Open")];
        let sent = c
            .with_proxy(NAME, PATH, Duration::from_secs(3))
            .method_call::<(u32,), _, _, _>(NAME, "Notify", ("Yatagarasu", 0u32, "mail-unread", esc(title), esc(body), actions, hints, -1i32));
        if let Ok((id,)) = sent {
            lock(&CLICKS).sent(id, target);
        }
        // what arrived while waiting for the answer is already read: the listener would not wake up for it
        drain(c);
        sent.is_ok()
    }

    fn drain(c: &Connection) {
        while matches!(c.process(Duration::ZERO), Ok(true)) {}
    }

    fn connect() -> Option<Bus> {
        let mut channel = Channel::get_private(BusType::Session).ok()?;
        channel.set_watch_enabled(true);
        let c = Connection::from(channel);
        let signal = |name: &'static str| MatchRule::new_signal(NAME, name).with_sender(NAME);
        let _ = c.add_match(signal("ActivationToken"), |given: (u32, String), _: &Connection, _: &Message| {
            lock(&CLICKS).token = given;
            true
        });
        let _ = c.add_match(signal("ActionInvoked"), |(id, action): (u32, String), _: &Connection, _: &Message| {
            let clicked = lock(&CLICKS).clicked(id, &action);
            if let Some((target, token)) = clicked {
                // on its own: opening a window takes time, and may send a notification
                std::thread::spawn(move || {
                    if let Some(open) = ON_CLICK.get() {
                        open(target, token);
                    }
                });
            }
            true
        });
        // a server that starts again counts from 1: those numbers are not ours any more
        // (add_match has no arg0: without it, every program that comes and goes would wake us)
        let rule = format!("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{NAME}'");
        if c.add_match_no_cb(&rule).is_ok() {
            c.start_receive(
                MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged").with_sender("org.freedesktop.DBus"),
                Box::new(|msg: Message, _: &Connection| {
                    // it may also be starting just now, for our first notification: that one is not lost
                    if msg.read3::<&str, &str, &str>().is_ok_and(|(name, before, _)| name == NAME && !before.is_empty()) {
                        lock(&CLICKS).targets.clear();
                    }
                    true
                }),
            );
        }
        let fd = c.channel().watch().fd;
        let bus = Arc::new(Mutex::new(c));
        let listened = bus.clone();
        std::thread::spawn(move || listen(&listened, fd));
        Some(bus)
    }

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    }
    const POLLIN: c_short = 1;

    /// Sleeps until something arrives, without holding the connection meanwhile.
    fn listen(bus: &Bus, fd: c_int) {
        loop {
            let mut p = PollFd { fd, events: POLLIN, revents: 0 };
            // SAFETY: one valid PollFd, on a descriptor that `bus` keeps open
            let n = unsafe { poll(&mut p, 1, -1) };
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            let c = lock(bus);
            drain(&c);
            if n < 0 || p.revents & !POLLIN != 0 || !c.channel().is_connected() {
                return;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_click_finds_its_target() {
            let mut c = Clicks::default();
            for i in 1..=(KEPT as u32 + 10) {
                c.sent(i, &format!("mail:a:{i}"));
            }
            assert_eq!(c.targets.len(), KEPT);
            assert_eq!(c.clicked(1, "default"), None, "too old");
            assert_eq!(c.clicked(70, "other"), None);
            c.token = (70, "t".into());
            assert_eq!(c.clicked(70, "default"), Some(("mail:a:70".into(), "t".into())));
            // from the history, again; the token was good for once
            assert_eq!(c.clicked(70, "default"), Some(("mail:a:70".into(), String::new())));
            // the token of another notification is not for this one
            c.token = (69, "t".into());
            assert_eq!(c.clicked(70, "default"), Some(("mail:a:70".into(), String::new())));
            // a number used again
            c.sent(70, "inbox");
            assert_eq!(c.clicked(70, "default"), Some(("inbox".into(), String::new())));
        }
    }
}
