//! IMAP access: folders, message list, reading, flags, moves.
//! Operations are synchronous (`imap` crate) and run in `spawn_blocking`; the
//! session is reused and recreated if it drops.

use crate::config::{self, Account, AuthKind, Security};
use crate::i18n;
use imap_proto::NameAttribute;
use mail_parser::{Address, MessageParser, MimeHeaders};
use native_tls::{TlsConnector, TlsStream};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::{TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub type Session = imap::Session<TlsStream<TcpStream>>;

/// Two IMAP sessions per account, reused across commands: one for what the
/// user is waiting for (opening a message, changing folder…) and one for
/// background work (folder counters, IDLE updates, conversations). This way a
/// slow server search does not block clicks.
#[derive(Default)]
pub struct ImapState {
    sessions: Mutex<HashMap<(String, Lane), Slot>>,
}

type Slot = Arc<Mutex<Option<Conn>>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Lane {
    Ui,
    Background,
    /// prefetch of recent messages into the cache
    Prefetch,
}

struct Conn {
    imap: Imap,
    /// socket handle, to change the read timeout
    tcp: TcpStream,
    last_used: Instant,
}

/// IMAP session that remembers the server's capabilities and the selected
/// folder: consecutive flags, moves and opens in the same folder do not repeat
/// SELECT (one network round trip less for each action).
///
/// `select`/`examine` here hide the session's own: whoever gets a `&mut Imap`
/// cannot change folder without it being recorded.
pub struct Imap {
    session: Session,
    pub caps: Caps,
    /// selected folder and whether it is read-write
    selected: Option<(String, bool)>,
}

impl std::ops::Deref for Imap {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.session
    }
}

impl std::ops::DerefMut for Imap {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}

impl Imap {
    pub fn new(mut session: Session) -> Imap {
        let caps = Caps::read(&mut session);
        Imap { session, caps, selected: None }
    }

    /// SELECT always run: needed when up-to-date counters matter.
    pub fn select(&mut self, folder: &str) -> Result<imap::types::Mailbox, String> {
        // if SELECT fails the server no longer has any folder selected
        self.selected = None;
        let m = self.session.select(folder).map_err(err)?;
        self.selected = Some((folder.to_string(), true));
        Ok(m)
    }

    /// The folder read-write, without SELECT if it is already the selected one.
    pub fn select_rw(&mut self, folder: &str) -> Result<(), String> {
        if self.selected.as_ref().is_some_and(|(f, rw)| *rw && f == folder) {
            return Ok(());
        }
        self.select(folder).map(|_| ())
    }

    /// The folder read-only (fine even if already selected read-write: FETCH
    /// uses BODY.PEEK and changes nothing).
    pub fn examine(&mut self, folder: &str) -> Result<(), String> {
        if self.selected.as_ref().is_some_and(|(f, _)| f == folder) {
            return Ok(());
        }
        self.selected = None;
        self.session.examine(folder).map_err(err)?;
        self.selected = Some((folder.to_string(), false));
        Ok(())
    }

    /// After an error the session state is no longer certain.
    fn forget_selection(&mut self) {
        self.selected = None;
    }
}

/// Server capabilities that change how we work, read once per connection
/// (before, every click on Gmail repeated CAPABILITY).
#[derive(Default, Clone, Copy, Debug)]
pub struct Caps {
    /// RFC 5819: folders and unread counts with a single command
    pub list_status: bool,
    /// Gmail extensions (X-GM-THRID)
    pub gmail: bool,
    /// RFC 7162 enabled: SELECT reports HIGHESTMODSEQ and only changed flags
    /// can be requested (`CHANGEDSINCE`)
    pub condstore: bool,
    /// RFC 6154: with LIST-EXTENDED the `\All`, `\Archive`… attributes arrive
    /// only when asking for `RETURN (SPECIAL-USE)`
    pub special_use: bool,
}

impl Caps {
    pub fn read(s: &mut Session) -> Caps {
        let Ok(c) = s.capabilities() else { return Caps::default() };
        let mut caps = Caps {
            list_status: c.has_str("LIST-STATUS"),
            gmail: c.has_str("X-GM-EXT-1"),
            condstore: false,
            special_use: c.has_str("SPECIAL-USE"),
        };
        let can_enable = c.has_str("CONDSTORE") && c.has_str("ENABLE");
        drop(c);
        if can_enable {
            caps.condstore = s
                .run_command_and_read_response("ENABLE CONDSTORE")
                .is_ok_and(|r| String::from_utf8_lossy(&r).to_ascii_uppercase().contains("CONDSTORE"));
        }
        caps
    }
}

/// Paths of special folders already known (from the folder cache): they avoid
/// a full `LIST` for every conversation, draft or sent message.
#[derive(Default, Clone, Debug)]
pub struct Roles {
    pub sent: Option<String>,
    pub drafts: Option<String>,
    pub all: Option<String>,
}

impl Roles {
    pub fn from_folders(folders: &[Folder]) -> Roles {
        let find = |r: &str| folders.iter().find(|f| f.role.as_deref() == Some(r)).map(|f| f.path.clone());
        Roles { sent: find("sent"), drafts: find("drafts"), all: find("all") }
    }

    fn get(&self, role: &str) -> Option<&String> {
        match role {
            "sent" => self.sent.as_ref(),
            "drafts" => self.drafts.as_ref(),
            "all" => self.all.as_ref(),
            _ => None,
        }
    }
}

/// Sessions idle for longer than this are closed (socket, TLS memory and
/// server slot freed); the next operation opens a new one.
pub const IDLE_CLOSE_AFTER: Duration = Duration::from_secs(5 * 60);

/// A recently used session is not checked again with NOOP: one network round
/// trip less for each click.
const FRESH_FOR: Duration = Duration::from_secs(20);

/// Normal read timeout (long commands like FETCH of large messages).
const READ_TIMEOUT: Duration = Duration::from_secs(90);
/// Timeout of the NOOP that checks a reused session: a connection that died
/// silently (Wi-Fi changed, NAT expired) costs at most this.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Credentials for IMAP/SMTP.
pub enum Creds {
    Password(String),
    /// OAuth2 access token (XOAUTH2)
    Bearer(String),
}

pub fn creds_for(account: &Account) -> Result<Creds, String> {
    match account.auth {
        AuthKind::Password => config::secret_for(account).map(Creds::Password),
        AuthKind::Oauth2 => crate::oauth::access_token(account).map(Creds::Bearer),
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub path: String,
    pub name: String,
    pub delimiter: Option<String>,
    /// inbox | sent | drafts | trash | junk | archive | flagged | all | null
    pub role: Option<String>,
    pub unread: u32,
    pub depth: usize,
    /// role declared by the server (special-use attribute), not inferred from the name
    #[serde(skip)]
    pub special: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub name: Option<String>,
    pub address: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummary {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub message_id: Option<String>,
    pub subject: String,
    pub from: Option<Contact>,
    pub to: Vec<Contact>,
    pub date: Option<i64>,
    pub preview: String,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub has_attachments: bool,
    /// RFC822 size in bytes (0 if the server does not provide it)
    #[serde(default)]
    pub size: u32,
    #[serde(default)]
    pub draft: bool,
    /// Message-IDs quoted by In-Reply-To and References: indexed in the cache to
    /// show the conversation without asking the server. They do not go to the UI.
    #[serde(skip)]
    pub refs: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    pub total: u32,
    pub messages: Vec<MessageSummary>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub index: u32,
    pub name: String,
    pub mime: String,
    pub size: usize,
}

/// Inline image (`cid:`), returned only once: the frontend turns it into a
/// `blob:` URL (no amplification, see AUD-002).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct InlinePart {
    pub cid: String,
    pub mime: String,
    /// bytes: the content is requested separately with `inline_part` (binary IPC)
    pub size: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FullMessage {
    pub account: String,
    pub uid: u32,
    pub folder: String,
    pub in_reply_to: Option<String>,
    pub draft: bool,
    pub subject: String,
    pub from: Option<Contact>,
    pub reply_to: Vec<Contact>,
    pub to: Vec<Contact>,
    pub cc: Vec<Contact>,
    pub date: Option<i64>,
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub html: Option<String>,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub inline: Vec<InlinePart>,
    pub flagged: bool,
    /// The receiving provider authenticated the `From` domain (DMARC, or DKIM
    /// aligned with it): only then is a trusted sender really that sender.
    pub sender_verified: bool,
}

const MAX_INLINE_PARTS: usize = 64;
const MAX_INLINE_BYTES: usize = 25 * 1024 * 1024;

/// Rejects CR/LF/NUL in strings that end up inside IMAP commands (the crate
/// does not validate them in `UID SEARCH`/`UID COPY`, see AUD-008).
fn imap_safe(s: &str) -> Result<&str, String> {
    if s.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(tr!("Characters not allowed"));
    }
    Ok(s)
}

/// Safe file name to show and save: no separators, control or text-direction
/// characters (RTLO), no hidden files (AUD-005).
pub fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .filter(|c| !matches!(*c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}'))
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim_end_matches(['.', ' ']);
    let mut out = if trimmed.is_empty() { i18n::t("attachment").to_string() } else { trimmed.to_string() };
    if out.chars().count() > 150 {
        let ext: String = std::path::Path::new(&out)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.len() <= 10)
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        out = out.chars().take(150 - ext.len()).collect::<String>() + &ext;
    }
    out
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| tr!("Could not resolve {0}: {1}", host, e))?;
    let mut last = tr!("No address for {0}", host);
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(15)) {
            Ok(s) => {
                s.set_read_timeout(Some(READ_TIMEOUT)).ok();
                // TCP keepalive: a connection that died silently is discovered
                // by the system instead of at the first command (IDLE too)
                let ka = socket2::TcpKeepalive::new()
                    .with_time(Duration::from_secs(60))
                    .with_interval(Duration::from_secs(15));
                let _ = socket2::SockRef::from(&s).set_tcp_keepalive(&ka);
                s.set_write_timeout(Some(Duration::from_secs(30))).ok();
                return Ok(s);
            }
            Err(e) => last = tr!("Connection to {0} failed: {1}", addr, e),
        }
    }
    Err(last)
}

/// Negotiates STARTTLS by hand: if the server does not support it the
/// operation fails, so the password never travels in clear text.
fn starttls_handshake(stream: TcpStream) -> Result<TcpStream, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut reader = BufReader::new(stream.try_clone().map_err(err)?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(err)?;
    if !line.starts_with("* OK") && !line.starts_with("* PREAUTH") {
        return Err(tr!("Unexpected IMAP greeting: {0}", line.trim()));
    }
    (&stream).write_all(b"y0 STARTTLS\r\n").map_err(err)?;
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(err)? == 0 {
            return Err(tr!("Connection closed during STARTTLS"));
        }
        if let Some(rest) = line.strip_prefix("y0 ") {
            if rest.to_ascii_uppercase().starts_with("OK") {
                return Ok(stream);
            }
            return Err(tr!("The server does not support STARTTLS: {0}", rest.trim()));
        }
    }
}

pub fn connect(account: &Account, creds: &Creds) -> Result<Session, String> {
    connect_with_handle(account, creds).map(|(s, _)| s)
}

/// Like `connect`, but also returns a handle to the socket: closing it
/// interrupts a running IDLE (see `idle.rs`).
/// A single TLS connector: system certificates are loaded once.
fn tls_connector() -> Result<TlsConnector, String> {
    static T: std::sync::OnceLock<TlsConnector> = std::sync::OnceLock::new();
    if let Some(t) = T.get() {
        return Ok(t.clone());
    }
    let t = TlsConnector::new().map_err(err)?;
    Ok(T.get_or_init(|| t).clone())
}

pub fn connect_with_handle(account: &Account, creds: &Creds) -> Result<(Session, TcpStream), String> {
    let tls = tls_connector()?;
    let stream = tcp(&account.imap_host, account.imap_port)?;
    let handle = stream.try_clone().map_err(err)?;
    let client = match account.imap_security {
        Security::Tls => {
            let tls_stream = tls
                .connect(&account.imap_host, stream)
                .map_err(|e| tr!("TLS handshake failed: {0}", e))?;
            let mut c = imap::Client::new(tls_stream);
            c.read_greeting().map_err(err)?;
            c
        }
        Security::Starttls => {
            let stream = starttls_handshake(stream)?;
            let tls_stream = tls
                .connect(&account.imap_host, stream)
                .map_err(|e| tr!("TLS handshake failed: {0}", e))?;
            let mut c = imap::Client::new(tls_stream);
            c.greeting_read = true;
            c
        }
    };
    let session = match creds {
        Creds::Password(pw) => client
            .login(&account.username, pw)
            .map_err(|(e, _)| tr!("IMAP login failed: {0}{1}", e, password_hint(&account.imap_host)))?,
        Creds::Bearer(token) => client
            .authenticate("XOAUTH2", &crate::oauth::XOAuth2::new(&account.username, token))
            .map_err(|(e, _)| {
                crate::oauth::invalidate(&account.id);
                tr!("IMAP OAuth sign-in failed: {0}", e)
            })?,
    };
    Ok((session, handle))
}

/// Whether the server answered "no" to the sign-in, as opposed to not being
/// reachable or being busy: only the user can do something about it.
pub fn sign_in_refused(error: &str) -> bool {
    let from = |template: &'static str| error.starts_with(template.split('{').next().unwrap_or_default());
    (from(i18n::t("IMAP login failed: {0}{1}")) || from(i18n::t("IMAP OAuth sign-in failed: {0}")))
        && error.contains("No Response: ")
        && !["UNAVAILABLE", "INUSE", "LIMIT"].iter().any(|busy| error.contains(busy))
        || error.contains("invalid_grant")
}

/// Large providers do not accept the account password for IMAP/SMTP: explains
/// what is needed instead.
pub fn password_hint(host: &str) -> &'static str {
    let h = host.to_ascii_lowercase();
    if h.ends_with("gmail.com") || h.ends_with("googlemail.com") {
        i18n::t("\n\nGmail does not accept the account password: create an “app password” (myaccount.google.com/apppasswords, requires 2-Step Verification) and paste it without spaces, or use OAuth2.")
    } else if h.ends_with("office365.com") || h.ends_with("outlook.com") || h.ends_with("hotmail.com") {
        i18n::t("\n\nMicrosoft has turned off password sign-in for IMAP/SMTP: use OAuth2.")
    } else if h.ends_with("mail.me.com") || h.ends_with("icloud.com") {
        i18n::t("\n\niCloud requires an “app-specific password” (account.apple.com → Sign-In and Security).")
    } else if h.ends_with("yahoo.com") || h.ends_with("aol.com") {
        i18n::t("\n\nAn “app password” generated from the account's security settings is needed.")
    } else {
        ""
    }
}

impl ImapState {
    pub fn reset(&self, account_id: &str) {
        for lane in [Lane::Ui, Lane::Background, Lane::Prefetch] {
            self.close_lane(account_id, lane);
        }
    }

    fn slot(&self, account_id: &str, lane: Lane) -> Slot {
        self.sessions.lock().unwrap().entry((account_id.to_string(), lane)).or_default().clone()
    }

    /// Runs `f` on the account's "interactive" session.
    pub fn with<T>(&self, account_id: &str, f: impl Fn(&mut Imap) -> Result<T, String>) -> Result<T, String> {
        self.with_lane(account_id, Lane::Ui, f)
    }

    /// Closes the session of a lane (e.g. prefetch finished).
    pub fn close_lane(&self, account_id: &str, lane: Lane) {
        let slot = self.sessions.lock().unwrap().remove(&(account_id.to_string(), lane));
        if let Some(slot) = slot
            && let Some(c) = slot.lock().unwrap_or_else(|p| p.into_inner()).take() {
                close(c);
            }
    }

    /// Closes the sessions idle for longer than `max_idle`. Busy sessions (lock
    /// held) are neither touched nor waited for.
    pub fn close_idle(&self, max_idle: Duration) {
        let slots: Vec<Slot> = self.sessions.lock().unwrap().values().cloned().collect();
        for slot in slots {
            let Ok(mut g) = slot.try_lock() else { continue };
            if g.as_ref().is_some_and(|c| c.last_used.elapsed() > max_idle)
                && let Some(c) = g.take() {
                    close(c);
                }
        }
    }

    /// Runs `f` on the account's session for the given lane. A reused session
    /// is first checked with a short NOOP; if `f` fails because the connection
    /// dropped it retries once with a new session. After a timeout it does not
    /// retry (it would double the wait) but discards the session: the late
    /// response would make it unreliable.
    pub fn with_lane<T>(&self, account_id: &str, lane: Lane, f: impl Fn(&mut Imap) -> Result<T, String>) -> Result<T, String> {
        let account = config::load().account(account_id)?.clone();
        let slot = self.slot(account_id, lane);
        let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
        for attempt in 0..2 {
            let fresh = guard.is_none();
            if fresh {
                let (session, tcp) = connect_with_handle(&account, &creds_for(&account)?)?;
                *guard = Some(Conn { imap: Imap::new(session), tcp, last_used: Instant::now() });
            }
            let conn = guard.as_mut().unwrap();
            if !fresh && conn.last_used.elapsed() > FRESH_FOR {
                let _ = conn.tcp.set_read_timeout(Some(PROBE_TIMEOUT));
                let alive = conn.imap.noop().is_ok();
                let _ = conn.tcp.set_read_timeout(Some(READ_TIMEOUT));
                if !alive {
                    *guard = None;
                    continue;
                }
            }
            let result = f(&mut conn.imap);
            conn.last_used = Instant::now();
            if result.is_err() {
                conn.imap.forget_selection();
            }
            // unsolicited responses (EXISTS, FETCH from other clients…): nobody
            // reads them on these sessions, and the queue would grow forever
            let _ = conn.imap.take_all_unsolicited();
            match result {
                Ok(v) => return Ok(v),
                Err(e) => match classify(&e) {
                    Failure::Dropped if attempt == 0 => *guard = None,
                    Failure::Dropped => {
                        *guard = None;
                        return Err(e);
                    }
                    Failure::Timeout => {
                        *guard = None;
                        return Err(tr!("The server is not responding (timeout): try again shortly"));
                    }
                    Failure::Other => return Err(e),
                },
            }
        }
        Err(tr!("IMAP connection not available"))
    }
}

/// Courtesy LOGOUT, without hanging on a server that does not answer.
fn close(mut c: Conn) {
    let _ = c.tcp.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = c.imap.logout();
}

#[derive(Debug, PartialEq)]
enum Failure {
    /// connection dropped: it makes sense to retry immediately with a new one
    Dropped,
    /// the server did not answer in time
    Timeout,
    /// command error (folder does not exist, permissions…): the session is fine
    Other,
}

fn classify(e: &str) -> Failure {
    let e = e.to_lowercase();
    // a read timeout on Linux arrives as EAGAIN ("resource temporarily unavailable")
    if ["timed out", "temporarily unavailable", "would block"].iter().any(|k| e.contains(k)) {
        Failure::Timeout
    } else if ["broken pipe", "connection", "eof", "reset", "tls"].iter().any(|k| e.contains(k)) {
        Failure::Dropped
    } else {
        Failure::Other
    }
}

/// Role of the folder and whether it comes from a server attribute (`true`) or from the name.
fn role_from(attrs: &[NameAttribute], path: &str) -> Option<(String, bool)> {
    for a in attrs {
        let r = match a {
            NameAttribute::Sent => "sent",
            NameAttribute::Drafts => "drafts",
            NameAttribute::Trash => "trash",
            NameAttribute::Junk => "junk",
            NameAttribute::Archive => "archive",
            NameAttribute::Flagged => "flagged",
            NameAttribute::All => "all",
            _ => continue,
        };
        return Some((r.into(), true));
    }
    if path.eq_ignore_ascii_case("inbox") {
        return Some(("inbox".into(), false));
    }
    let leaf = leaf_name(path);
    let r = NAME_ROLES.iter().find(|(n, _)| *n == leaf)?.1;
    Some((r.into(), false))
}

/// Names recognized when the server does not declare the role (English and
/// Italian servers), in order of preference: with several candidates (e.g.
/// "Junk" and "Posta indesiderata" on iCloud) the first wins.
const NAME_ROLES: &[(&str, &str)] = &[
    ("sent", "sent"),
    ("sent messages", "sent"),
    ("sent items", "sent"),
    ("posta inviata", "sent"),
    ("inviata", "sent"),
    ("inviati", "sent"),
    ("drafts", "drafts"),
    ("bozze", "drafts"),
    ("trash", "trash"),
    ("deleted messages", "trash"),
    ("deleted items", "trash"),
    ("cestino", "trash"),
    ("bin", "trash"),
    ("junk", "junk"),
    ("spam", "junk"),
    ("posta indesiderata", "junk"),
    ("archive", "archive"),
    ("archivio", "archive"),
    ("all mail", "all"),
    ("tutti i messaggi", "all"),
    ("starred", "flagged"),
    ("speciali", "flagged"),
];

fn leaf_name(path: &str) -> String {
    path.rsplit(['/', '.']).next().unwrap_or(path).to_lowercase()
}

/// Folder from a LIST line (`None` if not selectable).
fn folder_from(attrs: &[NameAttribute], delimiter: Option<&str>, path: &str) -> Option<Folder> {
    // `\NonExistent` (RFC 5258) implies `\Noselect`: with LIST-EXTENDED Gmail
    // marks the "[Gmail]" container this way
    let unselectable = |a: &NameAttribute| match a {
        NameAttribute::NoSelect => true,
        NameAttribute::Extension(x) => x.eq_ignore_ascii_case("\\NonExistent"),
        _ => false,
    };
    if attrs.iter().any(unselectable) {
        return None;
    }
    let delim = delimiter.map(str::to_string);
    let (name, depth) = match delimiter {
        Some(d) if !d.is_empty() => {
            let parts: Vec<&str> = path.split(d).collect();
            (parts.last().unwrap().to_string(), parts.len() - 1)
        }
        _ => (path.to_string(), 0),
    };
    let (role, special) = role_from(attrs, path).map_or((None, false), |(r, s)| (Some(r), s));
    Some(Folder { path: path.to_string(), name, delimiter: delim, role, unread: 0, depth, special })
}

/// Folders and unread counts. With LIST-STATUS (RFC 5819) one command is
/// enough; without it, one STATUS per folder, skipping those where unread
/// counts do not matter (Sent, Drafts, Trash, All Mail: on Gmail the last is slow).
pub fn list_folders(s: &mut Imap) -> Result<Vec<Folder>, String> {
    if s.caps.list_status {
        let special_use = s.caps.special_use;
        match list_status(s, special_use) {
            Ok(v) => return Ok(v),
            Err(e) if classify(&e) != Failure::Other => return Err(e),
            Err(_) => {} // response not understood: classic method
        }
    }
    let names = s.list(Some(""), Some("*")).map_err(err)?;
    let mut out: Vec<Folder> = names.iter().filter_map(|n| folder_from(n.attributes(), n.delimiter(), n.name())).collect();
    drop(names);
    for f in out.iter_mut() {
        if matches!(f.role.as_deref(), Some("sent" | "drafts" | "trash" | "all")) {
            continue;
        }
        if let Ok(st) = s.status(&f.path, "(UNSEEN)") {
            f.unread = st.unseen.unwrap_or(0);
        }
    }
    Ok(sort_folders(out))
}

/// `LIST "" "*" RETURN (STATUS (UNSEEN))`: a single round trip for the whole tree.
fn list_status(s: &mut Session, special_use: bool) -> Result<Vec<Folder>, String> {
    use imap_proto::types::{MailboxDatum, Response, StatusAttribute};
    let cmd = if special_use {
        r#"LIST "" "*" RETURN (SPECIAL-USE STATUS (UNSEEN))"#
    } else {
        r#"LIST "" "*" RETURN (STATUS (UNSEEN))"#
    };
    let raw = s.run_command_and_read_response(cmd).map_err(err)?;
    let mut rest: &[u8] = &raw;
    let mut out = Vec::new();
    let mut unseen: HashMap<String, u32> = HashMap::new();
    while !rest.is_empty() {
        let Ok((next, resp)) = imap_proto::parser::parse_response(rest) else { break };
        rest = next;
        match resp {
            Response::MailboxData(MailboxDatum::List { name_attributes, delimiter, name }) => {
                out.extend(folder_from(&name_attributes, delimiter.as_deref(), &name));
            }
            Response::MailboxData(MailboxDatum::Status { mailbox, status }) => {
                for a in status {
                    if let StatusAttribute::Unseen(n) = a {
                        unseen.insert(mailbox.to_string(), n);
                    }
                }
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Err(tr!("Invalid LIST-STATUS response"));
    }
    for f in out.iter_mut() {
        f.unread = unseen.get(&f.path).copied().unwrap_or(0);
    }
    Ok(sort_folders(out))
}

/// Unread count of a single folder (IDLE update: the whole tree is not needed).
pub fn folder_unread(s: &mut Session, path: &str) -> Result<u32, String> {
    Ok(s.status(path, "(UNSEEN)").map_err(err)?.unseen.unwrap_or(0))
}

fn sort_folders(mut out: Vec<Folder>) -> Vec<Folder> {
    // A single folder per role, so the sidebar does not show three "Junk"
    // folders. The one declared by the server wins (e.g. "[Gmail]/Cestino" over
    // the "Trash" label); without declarations the least nested one with the
    // preferred name (iCloud: "Junk" over "Posta indesiderata" and "Archive/Spam").
    // The others go back to being normal folders.
    let preference = |f: &Folder| {
        let name = NAME_ROLES.iter().position(|(n, _)| *n == leaf_name(&f.path)).unwrap_or(usize::MAX);
        (!f.special, f.depth, name, f.path.clone())
    };
    let mut best: HashMap<String, usize> = HashMap::new();
    for (i, f) in out.iter().enumerate() {
        let Some(r) = f.role.clone() else { continue };
        match best.get(&r) {
            Some(&j) if preference(&out[j]) <= preference(f) => {}
            _ => {
                best.insert(r, i);
            }
        }
    }
    let keep: HashSet<usize> = best.into_values().collect();
    for (i, f) in out.iter_mut().enumerate() {
        if !keep.contains(&i) {
            f.role = None;
        }
    }
    let rank = |r: &Option<String>| match r.as_deref() {
        Some("inbox") => 0,
        Some("flagged") => 1,
        Some("drafts") => 2,
        Some("sent") => 3,
        Some("archive") => 4,
        Some("junk") => 5,
        Some("trash") => 6,
        Some("all") => 7,
        _ => 10,
    };
    out.sort_by(|a, b| rank(&a.role).cmp(&rank(&b.role)).then(a.path.cmp(&b.path)));
    out
}

/// Compact UID set for IMAP: `1,2,3,4,8,9` → `1:4,8:9`.
pub fn uid_set(uids: &[u32]) -> String {
    let mut v = uids.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out = String::with_capacity(v.len() * 4);
    let mut i = 0;
    while i < v.len() {
        let start = v[i];
        let mut end = start;
        while i + 1 < v.len() && v[i + 1] == end + 1 {
            i += 1;
            end = v[i];
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&start.to_string());
        if end != start {
            out.push(':');
            out.push_str(&end.to_string());
        }
        i += 1;
    }
    out
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Whether the receiving provider authenticated the sender (AUD-021). The
/// provider adds its `Authentication-Results` on arrival, above every header
/// the sender wrote, so only the topmost one is read: a forged one sits below
/// it. iCloud writes one header per check (`dmarc.icloud.com`,
/// `dkim-verifier.icloud.com`, …): there the first verdict of each check
/// counts, and iCloud always reports DMARC, so a forged verdict comes too
/// late. iCloud's Hide My Email rewrites `From` to an `@icloud.com` alias
/// and keeps the original sender in `X-ICLOUD-HME` (`s=`): there iCloud's
/// DMARC verdict for that original domain counts. A message with more than
/// one `From` is never verified. Limit: with a
/// provider that adds no `Authentication-Results`, a forged one is the topmost.
fn sender_verified(msg: &mail_parser::Message, raw: &[u8], address: &str) -> bool {
    let Some((_, domain)) = address.rsplit_once('@') else { return false };
    if msg.headers().iter().filter(|h| h.name.as_str().eq_ignore_ascii_case("From")).count() != 1 {
        return false;
    }
    let values: Vec<String> = msg
        .headers()
        .iter()
        .filter(|h| h.name.as_str().eq_ignore_ascii_case("Authentication-Results"))
        .filter_map(|h| raw.get(h.offset_start as usize..h.offset_end as usize))
        .map(|v| String::from_utf8_lossy(v).into_owned())
        .collect();
    let hme = domain
        .eq_ignore_ascii_case("icloud.com")
        .then(|| msg.headers().iter().find(|h| h.name.as_str().eq_ignore_ascii_case("X-ICLOUD-HME")))
        .flatten()
        .and_then(|h| raw.get(h.offset_start as usize..h.offset_end as usize))
        .and_then(|v| {
            let v = String::from_utf8_lossy(v);
            v.split(';')
                .filter_map(|kv| kv.split_once('='))
                .find(|(k, _)| k.trim() == "s")
                .and_then(|(_, s)| s.trim().rsplit_once('@').map(|(_, d)| d.to_string()))
        });
    auth_results_pass(&values, domain, hme.as_deref())
}

/// One check of an `Authentication-Results`: method, result, properties.
type AuthCheck = (String, String, Vec<(String, String)>);

/// One `Authentication-Results` value (RFC 8601): authserv-id and its checks,
/// without comments.
fn parse_auth_results(value: &str) -> (String, Vec<AuthCheck>) {
    // comments (nested parentheses) can hold anything, ';' included
    let mut clean = String::with_capacity(value.len());
    let mut depth = 0u32;
    let mut escaped = false;
    for c in value.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if depth > 0 => escaped = true,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    let mut parts = clean.split(';');
    let id = parts.next().unwrap_or("").split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let checks = parts
        .filter_map(|resinfo| {
            let mut words = resinfo.split_whitespace();
            let (method, result) = words.next()?.split_once('=')?;
            let props = words
                .filter_map(|w| w.split_once('='))
                .map(|(k, v)| (k.to_ascii_lowercase(), v.trim_matches('"').to_string()))
                .collect();
            Some((method.to_ascii_lowercase(), result.to_ascii_lowercase(), props))
        })
        .collect();
    (id, checks)
}

/// The provider's `Authentication-Results`, topmost first: `dmarc=pass` for
/// this `From` domain, or `dkim=pass` with a signing domain aligned with it.
/// `hme_domain`: original sender's domain of an iCloud Hide My Email message.
fn auth_results_pass(values: &[String], from_domain: &str, hme_domain: Option<&str>) -> bool {
    let from = from_domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let Some(first) = values.first() else { return false };
    if from.is_empty() {
        return false;
    }
    let aligned = |d: &str| {
        let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
        let d = d.rsplit_once('@').map_or(d.as_str(), |(_, x)| x);
        d.contains('.') && (d == from || from.ends_with(&format!(".{d}")) || d.ends_with(&format!(".{from}")))
    };
    let pass = |method: &str, result: &str, props: &[(String, String)], hme: Option<&str>| {
        let has = |k: &str, ok: &dyn Fn(&str) -> bool| props.iter().any(|(n, v)| n == k && ok(v));
        let same = |d: &str, want: &str| d.trim_end_matches('.').eq_ignore_ascii_case(want.trim().trim_end_matches('.'));
        result == "pass"
            && match method {
                "dmarc" => has("header.from", &|d| same(d, &from) || hme.is_some_and(|h| same(d, h))),
                "dkim" => has("header.d", &aligned) || has("header.i", &aligned),
                _ => false,
            }
    };
    let (id, checks) = parse_auth_results(first);
    if !id.ends_with(".icloud.com") {
        return !id.contains('=') && checks.iter().any(|(m, r, p)| pass(m, r, p, None));
    }
    // iCloud: one header per check, the first verdict of each check counts
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        let (id, checks) = parse_auth_results(value);
        if !id.ends_with(".icloud.com") {
            break;
        }
        for (m, r, p) in checks {
            if seen.contains(&m) {
                continue;
            }
            if pass(&m, &r, &p, hme_domain) {
                return true;
            }
            seen.push(m);
        }
    }
    false
}

fn contact(addr: &mail_parser::Addr) -> Option<Contact> {
    Some(Contact {
        name: addr.name().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
        address: addr.address()?.to_string(),
    })
}

fn contacts(a: Option<&Address>) -> Vec<Contact> {
    a.map(|a| a.iter().filter_map(contact).collect()).unwrap_or_default()
}

/// Only the headers used for the list and the preview: the Received, DKIM,
/// ARC… chains often weigh 8–25 KB per message and are not needed here.
/// Content-Type/Transfer-Encoding are needed to decode the preview.
const SUMMARY_QUERY: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)] BODY.PEEK[TEXT]<0.4096>)";
/// For servers that answer badly to partial FETCH: no preview.
const SUMMARY_QUERY_LITE: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE CONTENT-TRANSFER-ENCODING MIME-VERSION)])";

fn fetch_summaries(s: &mut Session, folder: &str, set: &str, by_uid: bool) -> Result<Vec<MessageSummary>, String> {
    let run = |s: &mut Session, q: &str| if by_uid { s.uid_fetch(set, q) } else { s.fetch(set, q) };
    let fetches = match run(s, SUMMARY_QUERY) {
        Ok(f) => f,
        Err(e @ (imap::error::Error::Io(_) | imap::error::Error::ConnectionLost)) => return Err(err(e)),
        // malformed response (some servers get partial FETCH wrong): retry without preview
        Err(_) => run(s, SUMMARY_QUERY_LITE).map_err(err)?,
    };
    Ok(sort_desc(fetches.iter().filter_map(|f| summarize(f, folder)).collect()))
}

fn summarize(fetch: &imap::types::Fetch, folder: &str) -> Option<MessageSummary> {
    let uid = fetch.uid?;
    let mut raw = fetch.header().unwrap_or_default().to_vec();
    raw.extend_from_slice(fetch.text().unwrap_or_default());
    let msg = MessageParser::default().parse(&raw)?;
    let flags = fetch.flags();
    let preview = msg.body_preview(220).map(|p| collapse_spaces(&p)).unwrap_or_default();
    let ctype = msg
        .content_type()
        .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")))
        .unwrap_or_default()
        .to_lowercase();
    Some(MessageSummary {
        account: String::new(),
        folder: folder.to_string(),
        uid,
        message_id: msg.message_id().map(str::to_string),
        subject: msg.subject().unwrap_or("").to_string(),
        from: msg.from().and_then(|a| a.first()).and_then(contact),
        to: contacts(msg.to()),
        date: msg
            .date()
            .map(|d| d.to_timestamp())
            .or_else(|| fetch.internal_date().map(|d| d.timestamp())),
        preview,
        seen: flags.contains(&imap::types::Flag::Seen),
        flagged: flags.contains(&imap::types::Flag::Flagged),
        answered: flags.contains(&imap::types::Flag::Answered),
        has_attachments: ctype.starts_with("multipart/mixed"),
        size: fetch.size.unwrap_or(0),
        draft: flags.contains(&imap::types::Flag::Draft),
        refs: header_ids(&msg),
    })
}

/// Identifiers quoted by In-Reply-To and References, without `<>`.
fn header_ids(msg: &mail_parser::Message) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in [msg.in_reply_to(), msg.references()] {
        let list = h
            .as_text_list()
            .map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .or_else(|| h.as_text().map(|s| vec![s.to_string()]))
            .unwrap_or_default();
        for id in list {
            let id = id.trim().trim_matches(['<', '>']).to_string();
            if !id.is_empty() && id.len() < 500 && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// Consecutive spaces and line breaks reduced to one, in a single pass.
fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

fn sort_desc(mut v: Vec<MessageSummary>) -> Vec<MessageSummary> {
    v.sort_by(|a, b| b.date.cmp(&a.date).then(b.uid.cmp(&a.uid)));
    v
}

#[cfg(test)]
pub fn list_messages(
    s: &mut Imap,
    folder: &str,
    offset: u32,
    limit: u32,
) -> Result<MessagePage, String> {
    let mbox = s.select(folder)?;
    let total = mbox.exists;
    if total == 0 || offset >= total {
        return Ok(MessagePage { total, messages: vec![] });
    }
    let end = total - offset;
    let start = end.saturating_sub(limit.saturating_sub(1)).max(1);
    let messages = fetch_summaries(s, folder, &format!("{start}:{end}"), false)?;
    Ok(MessagePage { total, messages })
}

/// Like `list_messages`, but incremental with the cache: for the requested
/// window it asks the server only for UIDs and flags (a few dozen bytes per
/// message) and downloads headers and preview only for the messages the cache
/// does not have. Updates changed flags and forgets messages that disappeared.
///
/// With CONDSTORE (RFC 7162) the SELECT is often enough: if the message count,
/// UIDNEXT and HIGHESTMODSEQ match the last sync the folder has not changed
/// and the window is read from the cache; if only HIGHESTMODSEQ changed, only
/// the modified flags are requested (`CHANGEDSINCE`).
pub fn sync_page(
    s: &mut Imap,
    cache: &crate::cache::Cache,
    account: &str,
    folder: &str,
    offset: u32,
    limit: u32,
) -> Result<MessagePage, String> {
    let mbox = s.select(folder)?;
    let total = mbox.exists;
    let Some(validity) = mbox.uid_validity else {
        // server without UIDVALIDITY: no cache, classic behavior
        let end = total.saturating_sub(offset);
        if total == 0 || offset >= total {
            return Ok(MessagePage { total, messages: vec![] });
        }
        let start = end.saturating_sub(limit.saturating_sub(1)).max(1);
        return Ok(MessagePage { total, messages: fetch_summaries(s, folder, &format!("{start}:{end}"), false)? });
    };
    let modseq = mbox.highest_mod_seq.filter(|_| s.caps.condstore);
    let prev = cache.sync_mailbox(account, folder, validity);
    let now = crate::cache::MailboxState { total, uid_next: mbox.uid_next, modseq, ..Default::default() };

    // same shape (no message arrived or removed) and window already cached
    let same_shape = prev.total == total && prev.uid_next.is_some() && prev.uid_next == now.uid_next;
    let covered = offset.saturating_add(limit).min(total) <= prev.top;
    if same_shape && covered && modseq.is_some() && prev.modseq.is_some() {
        if modseq != prev.modseq {
            let changed = changed_flags(s, prev.low, prev.modseq.unwrap_or(0))?;
            cache.put_flags(account, folder, &changed);
        }
        cache.set_mailbox_state(account, folder, &crate::cache::MailboxState { top: prev.top, low: prev.low, ..now });
        let messages = cache.window(account, folder, prev.low, offset, limit);
        return Ok(MessagePage { total, messages: sort_desc(messages) });
    }

    if total == 0 || offset >= total {
        if offset == 0 {
            cache.remove_missing(account, folder, 1, u32::MAX, &Default::default());
        }
        cache.set_mailbox_state(account, folder, &now);
        return Ok(MessagePage { total, messages: vec![] });
    }
    let end = total - offset;
    let start = end.saturating_sub(limit.saturating_sub(1)).max(1);
    let window = s.fetch(format!("{start}:{end}"), "(UID FLAGS)").map_err(err)?;
    let state: Vec<(u32, bool, bool, bool)> = window.iter().filter_map(flag_state).collect();
    drop(window);
    let uids: Vec<u32> = state.iter().map(|x| x.0).collect();
    let mut known = cache.summaries(account, folder, &uids);
    let missing: Vec<u32> = uids.iter().copied().filter(|u| !known.contains_key(u)).collect();
    let mut changed = Vec::new();
    for &(uid, seen, flagged, answered) in &state {
        if let Some(m) = known.get_mut(&uid)
            && (m.seen, m.flagged, m.answered) != (seen, flagged, answered) {
                (m.seen, m.flagged, m.answered) = (seen, flagged, answered);
                changed.push((uid, seen, flagged, answered));
            }
    }
    cache.put_flags(account, folder, &changed);
    if !missing.is_empty() {
        for chunk in missing.chunks(100) {
            let fresh = fetch_summaries(s, folder, &uid_set(chunk), true)?;
            cache.put_summaries(account, folder, &fresh);
            known.extend(fresh.into_iter().map(|m| (m.uid, m)));
        }
    }
    // the cache holds exactly the server's messages with UID >= `low`, which
    // are the first `top` from the top: the next SELECTs without changes can
    // answer from there
    let extends = same_shape && prev.top > 0 && offset == prev.top;
    let mut next = now;
    if let (Some(&lo), Some(&hi)) = (uids.iter().min(), uids.iter().max()) {
        // at the top of the folder whatever is above the last UID disappears too,
        // continuing the previous window whatever is between the two, and if the
        // window reaches the first message whatever is below it too
        let hi = if offset == 0 { u32::MAX } else if extends { prev.low.saturating_sub(1).max(hi) } else { hi };
        let lo = if start == 1 { 1 } else { lo };
        cache.remove_missing(account, folder, lo, hi, &uids.iter().copied().collect());
        if offset == 0 || extends {
            next.top = offset + uids.len() as u32;
            next.low = if start == 1 { 1 } else { *uids.iter().min().unwrap() };
        }
    }
    cache.set_mailbox_state(account, folder, &next);
    let messages = sort_desc(uids.iter().filter_map(|u| known.remove(u)).collect());
    Ok(MessagePage { total, messages })
}

fn flag_state(f: &imap::types::Fetch) -> Option<(u32, bool, bool, bool)> {
    let fl = f.flags();
    Some((
        f.uid?,
        fl.contains(&imap::types::Flag::Seen),
        fl.contains(&imap::types::Flag::Flagged),
        fl.contains(&imap::types::Flag::Answered),
    ))
}

/// Flags of the messages (with UID >= `low`) changed after `modseq`.
fn changed_flags(s: &mut Imap, low: u32, modseq: u64) -> Result<Vec<(u32, bool, bool, bool)>, String> {
    let fetches = s
        .uid_fetch(format!("{}:*", low.max(1)), format!("(UID FLAGS) (CHANGEDSINCE {modseq})"))
        .map_err(err)?;
    Ok(fetches.iter().filter_map(flag_state).filter(|x| x.0 >= low).collect())
}

/// Messages larger than this are not prefetched (they are downloaded when opened).
pub const PREFETCH_MAX_SIZE: u32 = 4 << 20;

/// Downloads the given messages into the cache (BODY.PEEK: does not mark them
/// as read). A single EXAMINE, then blocks of 5 messages so as not to hold
/// everything in memory. Returns how many it saved.
pub fn prefetch(s: &mut Imap, cache: &crate::cache::Cache, account: &str, folder: &str, uids: &[u32]) -> Result<usize, String> {
    if uids.is_empty() {
        return Ok(0);
    }
    s.examine(folder)?;
    let mut n = 0;
    for chunk in uids.chunks(5) {
        let fetches = s.uid_fetch(uid_set(chunk), "(UID BODY.PEEK[])").map_err(err)?;
        let bodies: Vec<(u32, &[u8])> = fetches.iter().filter_map(|f| Some((f.uid?, f.body()?))).collect();
        cache.put_bodies(account, folder, &bodies);
        n += bodies.len();
    }
    Ok(n)
}

pub fn search(s: &mut Imap, cache: &crate::cache::Cache, account: &str, folder: &str, query: &str) -> Result<MessagePage, String> {
    s.examine(folder)?;
    let mut uids: Vec<u32> = s
        .uid_search(format!("CHARSET UTF-8 TEXT {}", quote(imap_safe(query)?)))
        .or_else(|_| s.uid_search(format!("TEXT {}", quote(query))))
        .map_err(err)?
        .into_iter()
        .collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(100);
    let messages = summaries_cached(s, cache, account, folder, &uids)?;
    Ok(MessagePage { total: messages.len() as u32, messages })
}

/// Summaries of the given messages: from the cache those that are there, from
/// the server (and then into the cache) only the missing ones.
fn summaries_cached(
    s: &mut Imap,
    cache: &crate::cache::Cache,
    account: &str,
    folder: &str,
    uids: &[u32],
) -> Result<Vec<MessageSummary>, String> {
    if uids.is_empty() {
        return Ok(vec![]);
    }
    let mut known = cache.summaries(account, folder, uids);
    let missing: Vec<u32> = uids.iter().copied().filter(|u| !known.contains_key(u)).collect();
    if !missing.is_empty() {
        let fresh = fetch_summaries(s, folder, &uid_set(&missing), true)?;
        cache.put_summaries(account, folder, &fresh);
        known.extend(fresh.into_iter().map(|m| (m.uid, m)));
    }
    Ok(sort_desc(uids.iter().filter_map(|u| known.remove(u)).collect()))
}

fn fetch_raw(s: &mut Imap, folder: &str, uid: u32) -> Result<(Vec<u8>, bool, bool), String> {
    s.examine(folder)?;
    let fetches = s.uid_fetch(uid.to_string(), "(UID FLAGS BODY.PEEK[])").map_err(err)?;
    let f = fetches.iter().next().ok_or_else(|| tr!("Message not found"))?;
    let flagged = f.flags().contains(&imap::types::Flag::Flagged);
    let draft = f.flags().contains(&imap::types::Flag::Draft);
    Ok((f.body().ok_or_else(|| tr!("Empty message body"))?.to_vec(), flagged, draft))
}

/// Downloads the whole message (without marking it as read): `(raw, flagged, draft)`.
pub fn download(s: &mut Imap, folder: &str, uid: u32) -> Result<(Vec<u8>, bool, bool), String> {
    fetch_raw(s, folder, uid)
}

/// Downloads, marks as read and parses (without the cache).
#[cfg(test)]
pub fn get_message(s: &mut Imap, folder: &str, uid: u32) -> Result<FullMessage, String> {
    let (raw, flagged, draft) = fetch_raw(s, folder, uid)?;
    s.select_rw(folder)?;
    let _ = s.uid_store(uid.to_string(), "+FLAGS.SILENT (\\Seen)");
    parse_full(&raw, folder, uid, flagged, draft)
}

/// Parses a downloaded message (from the server or the cache).
#[cfg(test)]
pub fn parse_full(raw: &[u8], folder: &str, uid: u32, flagged: bool, draft: bool) -> Result<FullMessage, String> {
    parse_full_with_inline(raw, folder, uid, flagged, draft).map(|(m, _)| m)
}

/// Bytes of an inline image, served separately (binary IPC) instead of as
/// Base64 inside the message JSON.
pub struct InlineData {
    pub cid: String,
    pub bytes: Vec<u8>,
}

/// `cid:` references in the HTML, collected in a single pass.
fn referenced_cids(html: &str) -> HashSet<&str> {
    html.match_indices("cid:")
        .map(|(i, _)| {
            let rest = &html[i + 4..];
            let end = rest.find(['"', '\'', ')', '<', '>', ' ', '\t', '\r', '\n']).unwrap_or(rest.len());
            &rest[..end]
        })
        .filter(|c| !c.is_empty())
        .collect()
}

pub fn parse_full_with_inline(raw: &[u8], folder: &str, uid: u32, flagged: bool, draft: bool) -> Result<(FullMessage, Vec<InlineData>), String> {
    let msg = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| tr!("Cannot parse the message"))?;

    let html = (msg.html_body_count() > 0
        && msg.html_part(0).map(|p| p.is_text_html()).unwrap_or(false))
    .then(|| msg.body_html(0).map(|h| h.into_owned()))
    .flatten();

    let mut attachments = Vec::new();
    let mut inline = Vec::new();
    let mut inline_data = Vec::new();
    let mut inline_bytes = 0usize;
    let cids = html.as_deref().map(referenced_cids).unwrap_or_default();
    for (i, part) in msg.attachments().enumerate() {
        let mime = part
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")))
            .unwrap_or_else(|| "application/octet-stream".into());
        // Inline images (cid:): returned only once, with caps on count and size
        if let Some(cid) = part.content_id() {
            let cid = cid.trim().trim_matches(['<', '>']).trim();
            let referenced = !cid.is_empty() && cids.contains(cid);
            if referenced && mime.starts_with("image/") {
                let size = part.contents().len();
                if inline.len() < MAX_INLINE_PARTS && inline_bytes + size <= MAX_INLINE_BYTES {
                    inline_bytes += size;
                    inline.push(InlinePart { cid: cid.to_string(), mime: mime.clone(), size });
                    inline_data.push(InlineData { cid: cid.to_string(), bytes: part.contents().to_vec() });
                }
                if part.attachment_name().is_none() {
                    continue;
                }
            }
        }
        attachments.push(Attachment {
            index: i as u32,
            name: part
                .attachment_name()
                .map(safe_filename)
                .unwrap_or_else(|| format!("{}-{}", i18n::t("attachment"), i + 1)),
            mime,
            size: part.contents().len(),
        });
    }

    let from = msg.from().and_then(|a| a.first()).and_then(contact);
    let sender_verified = from.as_ref().is_some_and(|c| sender_verified(&msg, raw, &c.address));
    let full = FullMessage {
        account: String::new(),
        uid,
        folder: folder.to_string(),
        in_reply_to: msg.in_reply_to().as_text().map(str::to_string),
        draft,
        subject: msg.subject().unwrap_or("").to_string(),
        from,
        reply_to: contacts(msg.reply_to()),
        to: contacts(msg.to()),
        cc: contacts(msg.cc()),
        date: msg.date().map(|d| d.to_timestamp()),
        message_id: msg.message_id().map(str::to_string),
        references: msg
            .references()
            .as_text_list()
            .map(|l| l.iter().map(|s| s.to_string()).collect())
            .or_else(|| msg.references().as_text().map(|s| vec![s.to_string()]))
            .unwrap_or_default(),
        text: msg.body_text(0).map(|t| t.into_owned()).unwrap_or_default(),
        html,
        attachments,
        inline,
        flagged,
        sender_verified,
    };
    Ok((full, inline_data))
}

/// Saves an attachment in ~/Downloads (or in home) and returns the path.
/// `raw` is the whole message (from the cache, or just downloaded).
pub fn save_attachment(raw: &[u8], index: u32) -> Result<std::path::PathBuf, String> {
    let msg = MessageParser::default().parse(raw).ok_or_else(|| tr!("Invalid message"))?;
    let part = msg.attachments().nth(index as usize).ok_or_else(|| tr!("Attachment not found"))?;
    let name = safe_filename(part.attachment_name().unwrap_or(i18n::t("attachment")));
    let home = std::path::PathBuf::from(std::env::var_os("HOME").ok_or_else(|| tr!("HOME is not set"))?);
    let dir = [home.join("Downloads"), home.join("Scaricati")] // "Scaricati": Downloads on Italian systems
        .into_iter()
        .find(|d| d.is_dir())
        .unwrap_or(home);
    let mut path = dir.join(&name);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{n}-{name}"));
        n += 1;
    }
    // create_new: never overwrite (nor follow a link created in the meantime)
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, part.contents()))
        .map_err(err)?;
    Ok(path)
}

/// Attachments of a message (for forwarding or reopening a draft).
pub fn attachment_parts(raw: &[u8]) -> Result<Vec<(String, String, Vec<u8>)>, String> {
    let msg = MessageParser::default().parse(raw).ok_or_else(|| tr!("Invalid message"))?;
    let mut out = Vec::new();
    let mut total = 0usize;
    for part in msg.attachments() {
        // inline images without a name stay in the original message
        let Some(name) = part.attachment_name() else { continue };
        total += part.contents().len();
        if total as u64 > crate::attachments::MAX_TOTAL {
            return Err(tr!("Original attachments too large to forward (over 25 MB)"));
        }
        let mime = part
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")))
            .unwrap_or_else(|| "application/octet-stream".into());
        out.push((name.to_string(), mime, part.contents().to_vec()));
    }
    Ok(out)
}

pub fn set_flag(s: &mut Imap, folder: &str, uid: u32, flag: &str, on: bool) -> Result<(), String> {
    set_flags(s, folder, &[uid], flag, on)
}

/// UIDs per command in bulk operations: contiguous UIDs collapse into ranges,
/// scattered ones make a long command line, which servers cap (RFC 7162: 8 KB).
const UID_CHUNK: usize = 500;

/// Sets or clears a flag on several messages of a folder (multi-selection),
/// one `UID STORE` per chunk.
pub fn set_flags(s: &mut Imap, folder: &str, uids: &[u32], flag: &str, on: bool) -> Result<(), String> {
    let flag = match flag {
        "seen" => "\\Seen",
        "flagged" => "\\Flagged",
        "answered" => "\\Answered",
        _ => return Err(tr!("Unknown flag")),
    };
    if uids.is_empty() {
        return Ok(());
    }
    s.select_rw(folder)?;
    let op = if on { "+" } else { "-" };
    for chunk in uids.chunks(UID_CHUNK) {
        s.uid_store(uid_set(chunk), format!("{op}FLAGS.SILENT ({flag})")).map_err(err)?;
    }
    Ok(())
}

/// Marks every message of the folder as read with a single STORE.
pub fn mark_all_read(s: &mut Imap, folder: &str) -> Result<(), String> {
    imap_safe(folder)?;
    if s.select(folder)?.exists == 0 {
        return Ok(());
    }
    s.store("1:*", "+FLAGS.SILENT (\\Seen)").map_err(err)?;
    Ok(())
}

pub fn move_message(s: &mut Imap, folder: &str, uid: u32, target: &str) -> Result<(), String> {
    move_messages(s, folder, &[uid], target)
}

/// Moves several messages of a folder (multi-selection): `UID MOVE` per chunk,
/// or COPY + `\Deleted` + EXPUNGE on servers without MOVE.
pub fn move_messages(s: &mut Imap, folder: &str, uids: &[u32], target: &str) -> Result<(), String> {
    imap_safe(target)?;
    if uids.is_empty() {
        return Ok(());
    }
    s.select_rw(folder)?;
    for chunk in uids.chunks(UID_CHUNK) {
        let set = uid_set(chunk);
        if s.uid_mv(&set, target).is_ok() {
            continue;
        }
        s.uid_copy(&set, quote(target)).map_err(err)?; // target validated above
        s.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").map_err(err)?;
        s.uid_expunge(&set).or_else(|_| s.expunge()).map_err(err)?;
    }
    Ok(())
}

/// Puts back messages just moved from `to` into `from` ("Undo"). Moved, they have
/// another UID: they are found by Message-ID, and of several copies the last to
/// arrive is the one. Returns the UIDs that left `from` and how many were found.
pub fn undo_move(s: &mut Imap, from: &str, to: &str, ids: &[String], known: &Roles) -> Result<(Vec<u32>, usize), String> {
    imap_safe(from)?;
    imap_safe(to)?;
    // real SELECT: the folder just modified must be read again
    s.select(from)?;
    let mut uids = Vec::new();
    for id in ids {
        let id = imap_safe(id)?.trim().trim_matches(['<', '>']);
        if id.is_empty() {
            continue;
        }
        // Gmail reads every header one by one, but has an index of its own
        let query = if s.caps.gmail {
            format!("X-GM-RAW {}", quote(&format!("rfc822msgid:{id}")))
        } else {
            format!("HEADER Message-ID {}", quote(&format!("<{id}>")))
        };
        uids.extend(s.uid_search(query).map_err(err)?.into_iter().max());
    }
    uids.sort_unstable();
    uids.dedup();
    let found = uids.len();
    // on Gmail everything is always in "All Mail": a copy gives the label back, nothing has to leave
    if s.caps.gmail && known.all.as_deref() == Some(from) {
        for chunk in uids.chunks(UID_CHUNK) {
            s.uid_copy(uid_set(chunk), quote(to)).map_err(err)?;
        }
        return Ok((Vec::new(), found));
    }
    move_messages(s, from, &uids, to)?;
    Ok((uids, found))
}

/// Folder to archive into: if the server has none (neither `\Archive` nor
/// `\All`) it is created next to the other special folders. Returns the updated tree.
pub fn ensure_archive(s: &mut Imap) -> Result<Vec<Folder>, String> {
    let folders = list_folders(s)?;
    if folders.iter().any(|f| matches!(f.role.as_deref(), Some("archive" | "all"))) {
        return Ok(folders);
    }
    let path = archive_path(&folders);
    if let Err(e) = s.create(&path) {
        let e = err(e);
        if !e.to_ascii_uppercase().contains("ALREADYEXISTS") {
            return Err(e);
        }
    }
    let _ = s.subscribe(&path);
    list_folders(s)
}

/// `Archive` at the same level as Sent/Trash (e.g. `INBOX.Archive` on
/// Courier/Cyrus, where everything lives under INBOX).
fn archive_path(folders: &[Folder]) -> String {
    let parent = folders
        .iter()
        .filter(|f| matches!(f.role.as_deref(), Some("sent" | "trash" | "drafts" | "junk")))
        .find_map(|f| {
            let d = f.delimiter.as_deref().filter(|d| !d.is_empty())?;
            let (p, _) = f.path.rsplit_once(d)?;
            Some(format!("{p}{d}"))
        });
    format!("{}Archive", parent.unwrap_or_default())
}

fn role_path(s: &mut Session, role: &str, known: &Roles) -> Result<Option<String>, String> {
    if let Some(p) = known.get(role) {
        return Ok(Some(p.clone()));
    }
    let names = s.list(Some(""), Some("*")).map_err(err)?;
    let folders = names.iter().filter_map(|n| folder_from(n.attributes(), n.delimiter(), n.name())).collect();
    Ok(sort_folders(folders).into_iter().find(|f| f.role.as_deref() == Some(role)).map(|f| f.path))
}

/// Copies a sent message into the "Sent" folder (if the server does not do it itself).
pub fn append_sent(s: &mut Imap, raw: &[u8], known: &Roles) -> Result<(), String> {
    if let Some(sent) = role_path(s, "sent", known)? {
        s.append(&sent, raw).flag(imap::types::Flag::Seen).finish().map_err(err)?;
    }
    Ok(())
}

/// Saves a draft in the Drafts folder and returns its folder and UID. The
/// previous draft (if given) is deleted only after saving.
pub fn save_draft(
    s: &mut Imap,
    raw: &[u8],
    message_id: &str,
    replace: Option<u32>,
    known: &Roles,
) -> Result<(String, Option<u32>), String> {
    let drafts = role_path(s, "drafts", known)?.ok_or_else(|| tr!("The server has no Drafts folder"))?;
    s.append(&drafts, raw)
        .flag(imap::types::Flag::Draft)
        .flag(imap::types::Flag::Seen)
        .finish()
        .map_err(err)?;
    // real SELECT: the folder just modified must be read again
    s.select(&drafts)?;
    let uid = s
        .uid_search(format!("HEADER Message-ID {}", quote(imap_safe(message_id)?)))
        .ok()
        .and_then(|u| u.into_iter().max());
    if let Some(old) = replace.filter(|old| Some(*old) != uid) {
        let _ = delete_uid(s, &drafts, old);
    }
    Ok((drafts, uid))
}

/// Permanently deletes a message (used for superseded drafts).
pub fn delete_uid(s: &mut Imap, folder: &str, uid: u32) -> Result<(), String> {
    s.select_rw(folder)?;
    s.uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)").map_err(err)?;
    s.uid_expunge(uid.to_string()).map(|_| ()).or_else(|_| s.expunge().map(|_| ())).map_err(err)
}

/// Messages of the same conversation: searches by Message-ID/References in the
/// current folder and in Sent.
/// Gmail: a single indexed search by thread id (`X-GM-THRID`) in "All Mail".
/// HEADER searches on Gmail scan the whole mailbox and can take tens of
/// seconds. `None` = not Gmail.
fn gmail_thread(s: &mut Imap, ctx: &ThreadCtx, folder: &str, uid: u32) -> Result<Option<Vec<MessageSummary>>, String> {
    if !s.caps.gmail {
        return Ok(None);
    }
    let Some(all) = role_path(s, "all", ctx.roles)? else { return Ok(None) };
    s.examine(folder)?;
    let raw = s.run_command_and_read_response(format!("UID FETCH {uid} (X-GM-THRID)")).map_err(err)?;
    let Some(thrid) = parse_thrid(&raw) else { return Ok(None) };
    s.examine(&all)?;
    let mut uids: Vec<u32> = s.uid_search(format!("X-GM-THRID {thrid}")).map_err(err)?.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(50);
    Ok(Some(summaries_cached(s, ctx.cache, ctx.account, &all, &uids)?))
}

/// What the conversation search needs besides the session.
pub struct ThreadCtx<'a> {
    pub roles: &'a Roles,
    pub cache: &'a crate::cache::Cache,
    pub account: &'a str,
}

fn parse_thrid(raw: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(raw);
    let start = text.find("X-GM-THRID ")? + "X-GM-THRID ".len();
    let digits: String = text[start..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

pub fn thread(s: &mut Imap, ctx: &ThreadCtx, folder: &str, uid: Option<u32>, ids: &[String]) -> Result<Vec<MessageSummary>, String> {
    if let Some(uid) = uid
        && let Some(list) = gmail_thread(s, ctx, folder, uid)? {
            return Ok(list);
        }
    let mut seen = HashSet::new();
    let mut ids: Vec<String> = ids
        .iter()
        .map(|i| i.trim().trim_matches(['<', '>']).to_string())
        .filter(|i| !i.is_empty() && imap_safe(i).is_ok() && i.len() < 500 && seen.insert(i.clone()))
        .collect();
    // the most recent references are at the end
    ids = ids.split_off(ids.len().saturating_sub(12));
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut folders = vec![folder.to_string()];
    if let Some(sent) = role_path(s, "sent", ctx.roles)?
        && sent != folder {
            folders.push(sent);
        }
    let mut out = Vec::new();
    for f in folders {
        if s.examine(&f).is_err() {
            continue;
        }
        // nested ORs: (Message-ID = id) OR (References contains id)
        let crit: Vec<String> = ids
            .iter()
            .map(|id| format!("OR HEADER Message-ID {q} HEADER References {q}", q = quote(id)))
            .collect();
        let query = crit.iter().skip(1).fold(crit[0].clone(), |acc, c| format!("OR {acc} {c}"));
        let Ok(uids) = s.uid_search(&query) else { continue };
        let mut uids: Vec<u32> = uids.into_iter().collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(50);
        out.extend(summaries_cached(s, ctx.cache, ctx.account, &f, &uids)?);
    }
    Ok(sort_desc(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_neutralized() {
        assert_eq!(safe_filename("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(safe_filename("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_filename(".."), "attachment");
        assert_eq!(safe_filename("ok\u{7}\u{1b}[31mred.txt"), "ok[31mred.txt");
        assert_eq!(safe_filename(".hidden.desktop"), "hidden.desktop");
        assert!(safe_filename(&"a".repeat(400)).chars().count() <= 150);
        assert!(safe_filename(&format!("{}.pdf", "a".repeat(400))).ends_with(".pdf"));
    }

    #[test]
    fn uid_sets_are_compact() {
        assert_eq!(uid_set(&[5, 1, 2, 3, 4, 8, 9, 10, 12]), "1:5,8:10,12");
        assert_eq!(uid_set(&[7]), "7");
        assert_eq!(uid_set(&[3, 3, 2]), "2:3");
        assert_eq!(uid_set(&[]), "");
    }

    #[test]
    fn cids_found_in_one_pass() {
        let c = referenced_cids(r#"<img src="cid:logo@x"><div style="background:url(cid:bg@y)">cid:</div>"#);
        assert!(c.contains("logo@x") && c.contains("bg@y"));
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn spaces_are_collapsed() {
        assert_eq!(collapse_spaces("  ciao\n\n  Mario\t !  "), "ciao Mario !");
    }

    #[test]
    fn gmail_thread_id_is_parsed() {
        assert_eq!(parse_thrid(b"* 12 FETCH (X-GM-THRID 1278455344230334865 UID 4)\r\n"), Some(1278455344230334865));
        assert_eq!(parse_thrid(b"* 12 FETCH (UID 4)\r\n"), None);
    }

    #[test]
    fn timeouts_are_not_retried() {
        assert_eq!(classify("Resource temporarily unavailable (os error 11)"), Failure::Timeout);
        assert_eq!(classify("connection timed out"), Failure::Timeout);
        assert_eq!(classify("Connection Lost"), Failure::Dropped);
        assert_eq!(classify("Broken pipe (os error 32)"), Failure::Dropped);
        assert_eq!(classify("No Response: [NONEXISTENT] Unknown Mailbox"), Failure::Other);
    }

    #[test]
    fn sender_is_verified_only_by_the_provider() {
        let ok = |values: &[&str], from: &str| auth_results_pass(&values.iter().map(|v| v.to_string()).collect::<Vec<_>>(), from, None);
        let gmail = "mx.google.com;\r\n       dkim=pass header.i=@bank.example header.s=s1 header.b=abc;\r\n       spf=pass (google.com: domain of a@bank.example designates 1.2.3.4 as permitted sender; really) smtp.mailfrom=a@bank.example;\r\n       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=bank.example";
        assert!(ok(&[gmail], "bank.example"));
        assert!(ok(&[gmail], "BANK.example"));
        assert!(!ok(&[gmail], "other.example"));
        assert!(ok(&["mx.example; dmarc=pass action=none header.from=bank.example"], "bank.example"));
        assert!(ok(&["mx.example; dkim=pass header.d=mail.bank.example"], "bank.example"));
        assert!(ok(&["mx.example; dkim=pass header.d=bank.example"], "news.bank.example"));
        // failures, unaligned signatures, SPF alone, results inside comments, no authserv-id
        assert!(!ok(&["mx.example; dmarc=fail header.from=bank.example"], "bank.example"));
        assert!(!ok(&["mx.example; dkim=pass header.d=attacker.example"], "bank.example"));
        assert!(!ok(&["mx.example; dkim=pass header.d=example"], "bank.example"));
        assert!(!ok(&["mx.example; spf=pass smtp.mailfrom=bank.example"], "bank.example"));
        assert!(!ok(&["mx.example; dmarc=pass"], "bank.example"));
        assert!(!ok(&["mx.example (; dmarc=pass header.from=bank.example)"], "bank.example"));
        assert!(!ok(&["dmarc=pass header.from=bank.example"], "bank.example"));
        assert!(!ok(&[], "bank.example"));
        // only the topmost header, unless the provider is iCloud
        assert!(!ok(&["mx.example; spf=softfail smtp.mailfrom=bank.example", "mx.example; dmarc=pass header.from=bank.example"], "bank.example"));
        let icloud = |dmarc: &str| {
            vec![
                "bimi.icloud.com; bimi=none".to_string(),
                "arc.icloud.com; arc=none".into(),
                format!("dmarc.icloud.com; dmarc={dmarc} header.from=bank.example"),
                "dkim-verifier.icloud.com; dkim=none".into(),
                "spf.icloud.com; spf=fail smtp.mailfrom=bank.example".into(),
                // forged by the sender, below the provider's verdicts
                "dmarc.icloud.com; dmarc=pass header.from=bank.example".into(),
                "dkim-verifier.icloud.com; dkim=pass header.d=bank.example".into(),
            ]
        };
        assert!(auth_results_pass(&icloud("pass"), "bank.example", None));
        assert!(!auth_results_pass(&icloud("fail"), "bank.example", None));
        assert!(!auth_results_pass(&icloud("none"), "bank.example", None));
        // Hide My Email: From is the icloud.com alias, DMARC is about the original sender
        assert!(auth_results_pass(&icloud("pass"), "icloud.com", Some("bank.example")));
        assert!(!auth_results_pass(&icloud("pass"), "icloud.com", Some("other.example")));
        assert!(!auth_results_pass(&icloud("fail"), "icloud.com", Some("bank.example")));
        // never with another provider, never through DKIM
        assert!(!ok(&["mx.google.com; dmarc=fail header.from=icloud.com; dkim=pass header.d=bank.example"], "icloud.com"));
        assert!(!auth_results_pass(&["mx.google.com; dmarc=pass header.from=bank.example".into()], "icloud.com", Some("bank.example")));
        let direct = ["dmarc.icloud.com; dmarc=fail header.from=icloud.com".to_string(), "dkim-verifier.icloud.com; dkim=pass header.d=bank.example".into()];
        assert!(!auth_results_pass(&direct, "icloud.com", Some("bank.example")));
    }

    #[test]
    fn only_the_topmost_authentication_results_counts() {
        let msg = |top: &str, from: &str| {
            format!(
                "Authentication-Results: {top}\r\nReceived: from x by mx.example\r\nAuthentication-Results: forged; dmarc=pass header.from=bank.example\r\n{from}Subject: hi\r\nContent-Type: text/html\r\n\r\n<img src=\"https://t.example/p.gif\">\r\n"
            )
        };
        let full = |raw: String| parse_full(raw.as_bytes(), "INBOX", 1, false, false).unwrap().sender_verified;
        let from = "From: Bank <alerts@bank.example>\r\n";
        assert!(full(msg("mx.example; dmarc=pass header.from=bank.example", from)));
        assert!(!full(msg("mx.example; dmarc=fail header.from=bank.example", from)));
        assert!(!full(msg("mx.example; dmarc=pass header.from=bank.example", &format!("{from}From: x@attacker.example\r\n"))));
        assert!(!full(format!("{from}Subject: hi\r\n\r\nhi\r\n")));
        let hme = |s: &str| {
            format!("Authentication-Results: dmarc.icloud.com; dmarc=pass header.from=bank.example\r\nX-ICLOUD-HME: p=x;d=y;s={s};f=z\r\nFrom: Bank <bank_example_abc@icloud.com>\r\n\r\nhi\r\n")
        };
        assert!(full(hme("alerts@bank.example")));
        assert!(!full(hme("alerts@other.example")));
    }

    #[test]
    fn imap_injection_is_rejected() {
        assert!(imap_safe("x\r\nA1 CREATE Pwned").is_err());
        assert!(imap_safe("café").is_ok());
    }
}

#[cfg(test)]
mod role_tests {
    use super::*;
    use imap_proto::types::{MailboxDatum, Response};

    fn parse(raw: &[u8]) -> Vec<Folder> {
        let mut rest = raw;
        let mut out = Vec::new();
        while !rest.is_empty() {
            let (next, resp) = imap_proto::parser::parse_response(rest).unwrap();
            rest = next;
            if let Response::MailboxData(MailboxDatum::List { name_attributes, delimiter, name }) = resp {
                out.extend(folder_from(&name_attributes, delimiter.as_deref(), &name));
            }
        }
        sort_folders(out)
    }

    #[test]
    fn declared_roles_win_over_names() {
        let f = parse(
            b"* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n\
              * LIST (\\HasNoChildren) \"/\" \"Trash\"\r\n\
              * LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Cestino\"\r\n\
              * LIST (\\All \\HasNoChildren) \"/\" \"[Gmail]/Tutti i messaggi\"\r\n",
        );
        let role = |p: &str| f.iter().find(|x| x.path == p).unwrap().role.clone();
        assert_eq!(role("[Gmail]/Tutti i messaggi").as_deref(), Some("all"));
        assert_eq!(role("[Gmail]/Cestino").as_deref(), Some("trash"));
        assert_eq!(role("Trash"), None);
        assert_eq!(role("INBOX").as_deref(), Some("inbox"));
    }

    #[test]
    fn one_folder_per_role() {
        // iCloud: \Sent declared, spam folders by name only
        let f = parse(
            b"* LIST () \"/\" \"INBOX\"\r\n\
              * LIST () \"/\" \"Posta inviata\"\r\n\
              * LIST (\\Sent) \"/\" \"Sent Messages\"\r\n\
              * LIST () \"/\" \"Archive\"\r\n\
              * LIST () \"/\" \"Archive/Spam\"\r\n\
              * LIST () \"/\" \"Posta indesiderata\"\r\n\
              * LIST () \"/\" \"Junk\"\r\n",
        );
        let role = |p: &str| f.iter().find(|x| x.path == p).unwrap().role.clone();
        assert_eq!(role("Sent Messages").as_deref(), Some("sent"));
        assert_eq!(role("Posta inviata"), None);
        assert_eq!(role("Junk").as_deref(), Some("junk"));
        assert_eq!(role("Posta indesiderata"), None);
        assert_eq!(role("Archive/Spam"), None);
        assert_eq!(role("Archive").as_deref(), Some("archive"));
    }

    #[test]
    fn nonexistent_containers_are_hidden() {
        let f = parse(b"* LIST (\\HasChildren \\NonExistent) \"/\" \"[Gmail]\"\r\n* LIST () \"/\" \"INBOX\"\r\n");
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn archive_created_next_to_special_folders() {
        let flat = parse(b"* LIST () \"/\" \"INBOX\"\r\n* LIST (\\Sent) \"/\" \"Sent\"\r\n");
        assert_eq!(archive_path(&flat), "Archive");
        let nested = parse(b"* LIST () \".\" \"INBOX\"\r\n* LIST () \".\" \"INBOX.Trash\"\r\n");
        assert_eq!(archive_path(&nested), "INBOX.Archive");
    }
}
