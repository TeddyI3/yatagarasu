//! Real-time incoming mail: one dedicated IMAP connection per account stays
//! in IDLE on INBOX (or polls if the server does not support IDLE).
//! On every change it reports to a `Sink` (the Tauri GUI or the standalone
//! background daemon over D-Bus) and, for new unread messages, shows a system
//! notification.

use crate::{config, desktop, i18n, mail};
use imap::types::UnsolicitedResponse;
use mail_parser::MessageParser;
use std::{
    collections::HashMap,
    net::TcpStream,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};

const IDLE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const POLL_EVERY: Duration = Duration::from_secs(120);
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Receives real-time events from the IDLE watchers: either the Tauri GUI
/// (which emits them to the webview) or the standalone daemon (which broadcasts
/// them on D-Bus).
pub trait Sink: Send + Sync + 'static {
    fn changed(&self, account: &str);
    fn health(&self, account: &str, ok: bool);
    /// Called with the system notification ID returned by `desktop::notify`,
    /// so click actions (`ActionInvoked`) can be matched back to Yatagarasu,
    /// and with what the click opens (see `target` in src/lib/tray.ts).
    fn notified(&self, _id: u32, _target: String) {}
}

/// Stop and wake signal with an interruptible wait: whoever is sleeping
/// (backoff, polling) wakes up as soon as it stops or is asked to reconnect,
/// without checking a flag at intervals.
#[derive(Default)]
pub struct Stop {
    flag: AtomicBool,
    /// Incremented on `wake()` (e.g. system resume from suspend) to force an
    /// immediate reconnect without stopping the watcher thread or losing its
    /// last-seen UID watermark.
    wake_gen: AtomicU64,
    lock: Mutex<()>,
    cv: Condvar,
}

impl Stop {
    pub fn load(&self, o: Ordering) -> bool {
        self.flag.load(o)
    }

    pub fn store(&self, v: bool, o: Ordering) {
        self.flag.store(v, o);
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        self.cv.notify_all();
    }

    pub fn generation(&self) -> u64 {
        self.wake_gen.load(Ordering::SeqCst)
    }

    pub fn wake(&self) {
        self.wake_gen.fetch_add(1, Ordering::SeqCst);
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        self.cv.notify_all();
    }

    /// Waits `d`, or until stopped, or until `wake()` advances the generation
    /// past `since_gen` (no intermediate wake-ups). Returns `true` if woken by
    /// `wake()` (not stopped, not timed out).
    fn sleep(&self, d: Duration, since_gen: u64) -> bool {
        let g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let _ = self.cv.wait_timeout_while(g, d, |_| {
            !self.flag.load(Ordering::SeqCst) && self.wake_gen.load(Ordering::SeqCst) == since_gen
        });
        !self.flag.load(Ordering::SeqCst) && self.wake_gen.load(Ordering::SeqCst) != since_gen
    }
}

struct Watch {
    stop: Arc<Stop>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

#[derive(Default)]
pub struct Watchers {
    running: Mutex<HashMap<String, Watch>>,
    health: Arc<Mutex<HashMap<String, bool>>>,
}

impl Watchers {
    /// Starts the watchers for the configured accounts and stops the removed ones.
    pub fn sync(&self, sink: Arc<dyn Sink>) {
        let ids: Vec<String> = config::load().accounts.into_iter().map(|a| a.id).collect();
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        let stale: Vec<String> = running.keys().filter(|k| !ids.contains(k)).cloned().collect();
        for id in stale {
            if let Some(w) = running.remove(&id) {
                stop_watch(w);
            }
            self.health.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
        }
        for id in ids {
            if running.contains_key(&id) {
                continue;
            }
            let w = Watch { stop: Arc::default(), socket: Arc::default() };
            let (stop, socket, sink, health_map, account) =
                (w.stop.clone(), w.socket.clone(), sink.clone(), self.health.clone(), id.clone());
            std::thread::Builder::new()
                .name(format!("idle-{id}"))
                .spawn(move || run(sink, health_map, account, stop, socket))
                .ok();
            running.insert(id, w);
        }
    }

    /// Restarts the watcher of an account (credentials or servers changed).
    pub fn restart(&self, sink: Arc<dyn Sink>, id: &str) {
        if let Some(w) = self.running.lock().unwrap_or_else(|p| p.into_inner()).remove(id) {
            stop_watch(w);
        }
        self.health.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        self.sync(sink);
    }

    /// Forces every active watcher to drop its current TCP socket and reconnect
    /// immediately while keeping its last-seen UID watermark (e.g. after system
    /// resume from suspend).
    pub fn reconnect_all(&self) {
        let running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        for w in running.values() {
            w.stop.wake();
            if let Some(s) = w.socket.lock().unwrap_or_else(|p| p.into_inner()).take() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Stops all watchers cleanly and closes their IMAP sockets.
    pub fn stop_all(&self) {
        let drained: Vec<Watch> = self
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .map(|(_, w)| w)
            .collect();
        self.health.lock().unwrap_or_else(|p| p.into_inner()).clear();
        for w in drained {
            stop_watch(w);
        }
    }

    /// Current IDLE health per watched account.
    pub fn health_snapshot(&self) -> Vec<(String, bool)> {
        self.health
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect()
    }
}

fn stop_watch(w: Watch) {
    w.stop.store(true, Ordering::SeqCst);
    if let Some(s) = w.socket.lock().unwrap_or_else(|p| p.into_inner()).take() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

/// Server responses that signal a change in the mailbox.
fn is_change(r: &UnsolicitedResponse) -> bool {
    matches!(
        r,
        UnsolicitedResponse::Exists(_)
            | UnsolicitedResponse::Expunge(_)
            | UnsolicitedResponse::Fetch { .. }
            | UnsolicitedResponse::Recent(_)
            | UnsolicitedResponse::Vanished { .. }
    )
}

/// Last known `(uid_validity, next_uid)` of INBOX for an account, preserved
/// across reconnects so unread messages arriving during sleep or a brief
/// network drop are still detected and notified once reconnected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Watermark {
    uid_validity: u32,
    next_uid: u32,
}

/// Decides which `next_uid` to start from after `EXAMINE INBOX` and whether
/// messages may have arrived while disconnected.
fn resume_cursor(prev: Option<Watermark>, uid_validity: Option<u32>, server_uid_next: u32) -> (u32, bool) {
    match (prev, uid_validity) {
        (Some(w), Some(cur_v)) if w.uid_validity == cur_v => (w.next_uid, server_uid_next > w.next_uid),
        _ => (server_uid_next, false),
    }
}

fn run(
    sink: Arc<dyn Sink>,
    health_map: Arc<Mutex<HashMap<String, bool>>>,
    account_id: String,
    stop: Arc<Stop>,
    socket: Arc<Mutex<Option<TcpStream>>>,
) {
    let mut backoff = Duration::from_secs(15);
    let mut watermark: Option<Watermark> = None;
    // refusals of the sign-in in a row: one may be a token that has just expired
    let refusals = std::cell::Cell::new(0u32);
    let on_change = || sink.changed(&account_id);
    let health = |ok: bool| {
        if !stop.load(Ordering::SeqCst) {
            health_map
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(account_id.clone(), ok);
            sink.health(&account_id, ok);
        }
    };
    while !stop.load(Ordering::SeqCst) {
        let epoch = stop.generation();
        let cfg = config::load();
        let Ok(account) = cfg.account(&account_id).cloned() else {
            return; // account removed
        };
        let email = account.email.clone();
        let on_new = |s: &mut mail::Session, uids: &[u32]| {
            if config::load().notifications {
                notify_new(s, &account_id, &email, uids, sink.as_ref());
            }
        };
        match watch_once(
            &account,
            &stop,
            &socket,
            &mut backoff,
            &mut watermark,
            epoch,
            &on_change,
            &on_new,
            &|| {
                refusals.set(0);
                health(true);
            },
        ) {
            Ok(()) if stop.load(Ordering::SeqCst) => return,
            Ok(()) => {
                // Reconnect requested (e.g. wake from suspend): brief settle for network.
                backoff = Duration::from_secs(5);
                stop.sleep(Duration::from_secs(2), stop.generation());
            }
            Err(_) if stop.load(Ordering::SeqCst) => return,
            // the connection was closed on purpose, to open a new one: only that one tells how it is
            Err(_) if stop.generation() != epoch => {
                backoff = Duration::from_secs(5);
                stop.sleep(Duration::from_secs(2), stop.generation());
            }
            Err(e) => {
                health(false);
                if mail::sign_in_refused(&e) {
                    refusals.set(refusals.get() + 1);
                    // once, until a sign-in works again
                    if refusals.get() == 2 && config::load().alerts
                        && let Some(id) = desktop::notify(&tr!("Sign-in refused"), &tr!("{0}: check the password or sign in again in the settings.", email))
                    {
                        sink.notified(id, "settings".into());
                    }
                }
                if stop.sleep(backoff, epoch) {
                    backoff = Duration::from_secs(5);
                    stop.sleep(Duration::from_secs(2), stop.generation());
                } else {
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }
}

/// Fetches UIDs `>= *next_uid`, notifies the sink of changes and calls `on_new`
/// for unread messages, advancing `*next_uid` and `*watermark`.
fn fetch_new(
    s: &mut mail::Session,
    next_uid: &mut u32,
    watermark: &mut Option<Watermark>,
    uid_validity: Option<u32>,
    on_change: &dyn Fn(),
    on_new: &dyn Fn(&mut mail::Session, &[u32]),
) -> Result<(), String> {
    let start = *next_uid;
    // a single FETCH for the new messages: UID and flags (for the unread ones)
    let fresh: Vec<(u32, bool)> = s
        .uid_fetch(format!("{start}:*"), "(UID FLAGS)")
        .map_err(|e| e.to_string())?
        .iter()
        .filter_map(|f| Some((f.uid?, f.flags().contains(&imap::types::Flag::Seen))))
        .filter(|(u, _)| *u >= start) // "n:*" always returns at least the last one
        .collect();
    let _ = s.take_all_unsolicited();
    on_change();
    let Some(max) = fresh.iter().map(|(u, _)| *u).max() else { return Ok(()) };
    let unseen: Vec<u32> = fresh.iter().filter(|(_, seen)| !seen).map(|(u, _)| *u).collect();
    *next_uid = max + 1;
    if let Some(v) = uid_validity {
        *watermark = Some(Watermark { uid_validity: v, next_uid: *next_uid });
    }
    if !unseen.is_empty() {
        on_new(s, &unseen);
    }
    Ok(())
}

/// One connection: IDLE/polling until it drops, is stopped, or is asked to reconnect.
#[allow(clippy::too_many_arguments)]
fn watch_once(
    account: &config::Account,
    stop: &Stop,
    socket: &Mutex<Option<TcpStream>>,
    backoff: &mut Duration,
    watermark: &mut Option<Watermark>,
    wake_gen: u64,
    on_change: &dyn Fn(),
    on_new: &dyn Fn(&mut mail::Session, &[u32]),
    on_ready: &dyn Fn(),
) -> Result<(), String> {
    let (mut s, tcp) = mail::connect_with_handle(account, &mail::creds_for(account)?)?;
    *socket.lock().unwrap_or_else(|p| p.into_inner()) = tcp.try_clone().ok();
    if stop.load(Ordering::SeqCst) || stop.generation() != wake_gen {
        return Ok(());
    }
    let has_idle = s.capabilities().map(|c| c.has_str("IDLE")).unwrap_or(false);
    let mbox = s.examine("INBOX").map_err(|e| e.to_string())?;
    let server_uid_next = mbox.uid_next.unwrap_or(1);
    let (mut next_uid, missed) = resume_cursor(*watermark, mbox.uid_validity, server_uid_next);
    if let Some(v) = mbox.uid_validity {
        *watermark = Some(Watermark { uid_validity: v, next_uid });
    }
    *backoff = Duration::from_secs(15);

    if missed {
        fetch_new(&mut s, &mut next_uid, watermark, mbox.uid_validity, on_change, on_new)?;
    }
    // after what arrived in the meantime: who waits for a check then knows whether there was something
    on_ready();

    loop {
        if stop.load(Ordering::SeqCst) || stop.generation() != wake_gen {
            let _ = s.logout();
            return Ok(());
        }
        // `changed`: the server reported something (new, deleted, flags).
        // When the 20 minutes of IDLE expire, or after an empty NOOP, the UI is
        // not notified: before, every expiry triggered a useless sync.
        let mut changed = false;
        if has_idle {
            let mut idle = s.idle();
            idle.timeout(IDLE_TIMEOUT).keepalive(false);
            idle.wait_while(|r| {
                if is_change(&r) {
                    changed = true;
                    false
                } else {
                    true // "* OK still here" and the like: keep waiting
                }
            })
            .map_err(|e| e.to_string())?;
            drop(idle);
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(90)));
        } else {
            stop.sleep(POLL_EVERY, wake_gen);
            if stop.load(Ordering::SeqCst) || stop.generation() != wake_gen {
                continue;
            }
            s.noop().map_err(|e| e.to_string())?;
        }
        // drain the queue of unsolicited responses (otherwise it grows forever)
        changed |= s.take_all_unsolicited().fold(false, |c, r| c | is_change(&r));
        if stop.load(Ordering::SeqCst) || stop.generation() != wake_gen || !changed {
            continue;
        }
        fetch_new(&mut s, &mut next_uid, watermark, mbox.uid_validity, on_change, on_new)?;
    }
}

fn notify_new(s: &mut mail::Session, id: &str, account: &str, uids: &[u32], sink: &dyn Sink) {
    if uids.len() > 3 {
        if let Some(n) = desktop::notify(&tr!("{0} new messages", uids.len()), account) {
            sink.notified(n, "inbox".into());
        }
        return;
    }
    let set = uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    // only the two headers we need, not the Received/DKIM chains
    let Ok(fetches) = s.uid_fetch(&set, "(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])") else { return };
    for f in fetches.iter() {
        let Some(msg) = f.header().and_then(|h| MessageParser::default().parse(h)) else { continue };
        let from = msg
            .from()
            .and_then(|a| a.first())
            .map(|a| a.name().map(str::to_string).unwrap_or_else(|| a.address().unwrap_or("").to_string()))
            .unwrap_or_default();
        let subject: String = msg.subject().map(str::to_string).unwrap_or_else(|| tr!("(no subject)")).chars().take(140).collect();
        if let Some(n) = desktop::notify(if from.is_empty() { i18n::t("New message") } else { &from }, &subject) {
            sink.notified(n, f.uid.map_or_else(|| "inbox".into(), |uid| format!("mail:{id}:{uid}")));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn resume_cursor_detects_missed_mail_only_with_same_uidvalidity() {
        // First connection: start at server's uid_next, do not notify old mail.
        assert_eq!(resume_cursor(None, Some(42), 100), (100, false));
        // Reconnect with same uid_validity and higher uid_next: catch up from watermark.
        let prev = Some(Watermark { uid_validity: 42, next_uid: 100 });
        assert_eq!(resume_cursor(prev, Some(42), 103), (100, true));
        // Reconnect with same uid_validity and no new mail.
        assert_eq!(resume_cursor(prev, Some(42), 100), (100, false));
        // Mailbox recreated (uid_validity changed): reset safely, no spam.
        assert_eq!(resume_cursor(prev, Some(99), 150), (150, false));
        // Server without uid_validity: reset safely.
        assert_eq!(resume_cursor(prev, None, 150), (150, false));
    }

    #[test]
    fn stop_wake_interrupts_sleep_without_stopping() {
        let stop = Arc::new(Stop::default());
        let st = stop.clone();
        let epoch = stop.generation();
        let h = std::thread::spawn(move || st.sleep(Duration::from_secs(30), epoch));
        std::thread::sleep(Duration::from_millis(30));
        let t = std::time::Instant::now();
        stop.wake();
        assert!(h.join().unwrap());
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(!stop.load(Ordering::SeqCst));
    }

    /// IDLE against Dovecot (see e2e_test.rs): a message appended from another
    /// connection wakes up the watcher, which sees only the new unread UID.
    pub fn idle_wakes_on_new_mail(account: &config::Account, creds: &mail::Creds) {
        let stop = Arc::new(Stop::default());
        let socket: Arc<Mutex<Option<TcpStream>>> = Arc::default();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u32>>();
        let (changed_tx, changed_rx) = std::sync::mpsc::channel::<()>();
        let mut acc = account.clone();
        if let mail::Creds::Password(p) = creds {
            acc.fallback_password = Some(p.clone());
        }
        let (st, so) = (stop.clone(), socket.clone());
        let h = std::thread::spawn(move || {
            let mut b = Duration::from_secs(1);
            let mut wm = None;
            let epoch = st.generation();
            let tx = Mutex::new(tx);
            let ctx = Mutex::new(changed_tx);
            let r = watch_once(
                &acc,
                &st,
                &so,
                &mut b,
                &mut wm,
                epoch,
                &|| {
                    let _ = ctx.lock().unwrap().send(());
                },
                &|_, uids| {
                    let _ = tx.lock().unwrap().send(uids.to_vec());
                },
                &|| {},
            );
            // after stopping, closing the socket produces an expected error
            assert!(r.is_ok() || st.load(Ordering::SeqCst), "watcher: {r:?}");
        });
        std::thread::sleep(Duration::from_millis(800)); // the watcher enters IDLE
        let mut s = mail::connect(account, creds).unwrap();
        s.append("INBOX", b"From: a@example.test\r\nSubject: IDLE\r\n\r\nhello\r\n").finish().unwrap();
        changed_rx.recv_timeout(Duration::from_secs(10)).expect("no wake-up from IDLE");
        let uids = rx.recv_timeout(Duration::from_secs(10)).expect("no new message reported");
        assert_eq!(uids.len(), 1);
        // stop: closing the socket interrupts IDLE immediately
        let t = std::time::Instant::now();
        stop.store(true, Ordering::SeqCst);
        if let Some(sock) = socket.lock().unwrap().take() {
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
        h.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(5));
        let _ = s.logout();
    }
}
