//! Real-time incoming mail: one dedicated IMAP connection per account stays
//! in IDLE on INBOX (or polls if the server does not support IDLE).
//! On every change it emits `mail://changed` and, for new unread messages, a
//! system notification.

use crate::{config, desktop, i18n, mail};
use mail_parser::MessageParser;
use serde::Serialize;
use std::{
    collections::HashMap,
    net::TcpStream,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};
use imap::types::UnsolicitedResponse;
use tauri::{AppHandle, Emitter};

const IDLE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const POLL_EVERY: Duration = Duration::from_secs(120);
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Stop signal with an interruptible wait: whoever is sleeping (backoff,
/// polling) wakes up as soon as it stops, without checking a flag at intervals.
#[derive(Default)]
pub struct Stop {
    flag: AtomicBool,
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

    /// Waits `d` or until stopped (no intermediate wake-ups).
    fn sleep(&self, d: Duration) {
        let g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let _ = self.cv.wait_timeout_while(g, d, |_| !self.flag.load(Ordering::SeqCst));
    }
}

struct Watch {
    stop: Arc<Stop>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

#[derive(Default)]
pub struct Watchers {
    running: Mutex<HashMap<String, Watch>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Changed {
    account: String,
}

/// State of the real-time connection: with a healthy IDLE the UI does not need
/// the periodic check of the Inbox.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Health {
    account: String,
    ok: bool,
}

impl Watchers {
    /// Starts the watchers for the configured accounts and stops the removed ones.
    pub fn sync(&self, app: &AppHandle) {
        let ids: Vec<String> = config::load().accounts.into_iter().map(|a| a.id).collect();
        let mut running = self.running.lock().unwrap();
        let stale: Vec<String> = running.keys().filter(|k| !ids.contains(k)).cloned().collect();
        for id in stale {
            if let Some(w) = running.remove(&id) {
                stop_watch(w);
            }
        }
        for id in ids {
            if running.contains_key(&id) {
                continue;
            }
            let w = Watch { stop: Arc::default(), socket: Arc::default() };
            let (stop, socket, app, account) = (w.stop.clone(), w.socket.clone(), app.clone(), id.clone());
            std::thread::Builder::new()
                .name(format!("idle-{id}"))
                .spawn(move || run(app, account, stop, socket))
                .ok();
            running.insert(id, w);
        }
    }

    /// Restarts the watcher of an account (credentials or servers changed).
    pub fn restart(&self, app: &AppHandle, id: &str) {
        if let Some(w) = self.running.lock().unwrap().remove(id) {
            stop_watch(w);
        }
        self.sync(app);
    }
}

fn stop_watch(w: Watch) {
    w.stop.store(true, Ordering::SeqCst);
    if let Some(s) = w.socket.lock().unwrap().take() {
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

fn run(app: AppHandle, account_id: String, stop: Arc<Stop>, socket: Arc<Mutex<Option<TcpStream>>>) {
    let mut backoff = Duration::from_secs(15);
    let on_change = || {
        let _ = app.emit("mail://changed", Changed { account: account_id.clone() });
    };
    let health = |ok: bool| {
        let _ = app.emit("mail://idle", Health { account: account_id.clone(), ok });
    };
    while !stop.load(Ordering::SeqCst) {
        let cfg = config::load();
        let Ok(account) = cfg.account(&account_id).cloned() else {
            return; // account removed
        };
        let email = account.email.clone();
        let on_new = |s: &mut mail::Session, uids: &[u32]| {
            if config::load().notifications {
                notify_new(s, &email, uids);
            }
        };
        match watch_once(&account, &stop, &socket, &mut backoff, &on_change, &on_new, &|| health(true)) {
            Ok(()) => return,
            Err(_) if stop.load(Ordering::SeqCst) => return,
            Err(_) => {
                health(false);
                stop.sleep(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
}

/// One connection: IDLE/polling until it drops or is stopped.
fn watch_once(
    account: &config::Account,
    stop: &Stop,
    socket: &Mutex<Option<TcpStream>>,
    backoff: &mut Duration,
    on_change: &dyn Fn(),
    on_new: &dyn Fn(&mut mail::Session, &[u32]),
    on_ready: &dyn Fn(),
) -> Result<(), String> {
    let (mut s, tcp) = mail::connect_with_handle(account, &mail::creds_for(account)?)?;
    *socket.lock().unwrap() = tcp.try_clone().ok();
    if stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let has_idle = s.capabilities().map(|c| c.has_str("IDLE")).unwrap_or(false);
    let mbox = s.examine("INBOX").map_err(|e| e.to_string())?;
    let mut next_uid = mbox.uid_next.unwrap_or(1);
    *backoff = Duration::from_secs(15);
    on_ready();

    loop {
        if stop.load(Ordering::SeqCst) {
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
            stop.sleep(POLL_EVERY);
            if stop.load(Ordering::SeqCst) {
                continue;
            }
            s.noop().map_err(|e| e.to_string())?;
        }
        // drain the queue of unsolicited responses (otherwise it grows forever)
        changed |= s.take_all_unsolicited().fold(false, |c, r| c | is_change(&r));
        if stop.load(Ordering::SeqCst) || !changed {
            continue;
        }

        // a single FETCH for the new messages: UID and flags (for the unread ones)
        let fresh: Vec<(u32, bool)> = s
            .uid_fetch(format!("{next_uid}:*"), "(UID FLAGS)")
            .map_err(|e| e.to_string())?
            .iter()
            .filter_map(|f| Some((f.uid?, f.flags().contains(&imap::types::Flag::Seen))))
            .filter(|(u, _)| *u >= next_uid) // "n:*" always returns at least the last one
            .collect();
        let _ = s.take_all_unsolicited();
        on_change();
        let Some(max) = fresh.iter().map(|(u, _)| *u).max() else { continue };
        let unseen: Vec<u32> = fresh.iter().filter(|(_, seen)| !seen).map(|(u, _)| *u).collect();
        next_uid = max + 1;
        if !unseen.is_empty() {
            on_new(&mut s, &unseen);
        }
    }
}

fn notify_new(s: &mut mail::Session, account: &str, uids: &[u32]) {
    if uids.len() > 3 {
        desktop::notify(&tr!("{0} new messages", uids.len()), account);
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
        desktop::notify(if from.is_empty() { i18n::t("New message") } else { &from }, &subject);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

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
            let tx = Mutex::new(tx);
            let ctx = Mutex::new(changed_tx);
            let r = watch_once(&acc, &st, &so, &mut b, &|| { let _ = ctx.lock().unwrap().send(()); }, &|_, uids| {
                let _ = tx.lock().unwrap().send(uids.to_vec());
            }, &|| {});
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
