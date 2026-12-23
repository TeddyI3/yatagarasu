//! The icon of the background daemon in the system tray (Linux).
//!
//! The daemon has no GTK, so the icon is spoken directly on its D-Bus
//! connection: `org.kde.StatusNotifierItem` for the icon and
//! `com.canonical.dbusmenu` for the menu, which the desktop draws with its own
//! look. KDE Plasma, Waybar and the shells for Hyprland/Sway show them; GNOME
//! needs the "AppIndicator and KStatusNotifierItem Support" extension.
//! The protocol goes over the bus: X11 and Wayland are the same.
//!
//! Nothing here decides what the daemon does: a choice in the menu becomes an
//! `Action` for its main loop, which then calls `update` with the real state.

use crate::i18n;
use dbus::{
    arg::{PropMap, RefArg, Variant},
    blocking::Connection,
    channel::{MatchingReceiver, Sender},
    message::MatchRule,
    Message, Path,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

// ---------- state ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// some account has not answered yet
    Starting,
    Running,
    Paused,
    /// at least one account is not connected
    Error,
}

impl State {
    pub fn id(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Running => "running",
            State::Paused => "paused",
            State::Error => "error",
        }
    }
}

/// What the daemon is doing, from its own watchers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub accounts: usize,
    /// names of the accounts that are not connected
    pub offline: Vec<String>,
    /// a check asked from the menu is going on
    pub checking: bool,
}

impl Status {
    /// `accounts`: id and name of each; `health`: what each watcher last said.
    pub fn of(paused: bool, checking: bool, accounts: &[(String, String)], health: &[(String, bool)]) -> Self {
        let health: HashMap<&str, bool> = health.iter().map(|(id, ok)| (id.as_str(), *ok)).collect();
        let offline: Vec<String> = accounts.iter().filter(|(id, _)| health.get(id.as_str()) == Some(&false)).map(|(_, name)| name.clone()).collect();
        let state = if paused {
            State::Paused
        } else if !offline.is_empty() {
            State::Error
        } else if accounts.iter().any(|(id, _)| !health.contains_key(id.as_str())) {
            State::Starting
        } else {
            State::Running
        };
        Self { state, accounts: accounts.len(), offline: if paused { vec![] } else { offline }, checking: checking && !paused }
    }

    /// One line for the tooltip and the menu.
    pub fn text(&self) -> String {
        match self.state {
            State::Paused => tr!("Paused: new mail is not announced"),
            State::Error => tr!("Not connected: {0}", self.offline.join(", ")),
            State::Starting => tr!("Connecting…"),
            State::Running if self.accounts == 0 => tr!("No account yet"),
            State::Running if self.accounts == 1 => tr!("Watching for new mail"),
            State::Running => tr!("Watching for new mail in {0} accounts", self.accounts),
        }
    }
}

// ---------- menu ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// opens the window there (see `target` in src/lib/tray.ts)
    Show(&'static str),
    Check,
    Pause,
    Resume,
    Restart,
    Quit,
}

struct Entry {
    id: i32,
    label: String,
    icon: &'static str,
    enabled: bool,
    /// None: a separator, or a line that only informs
    action: Option<Action>,
}

/// The menu for a state. An entry keeps its id: the desktop may still click on the menu of a moment ago.
fn menu(s: &Status) -> Vec<Entry> {
    let on = |id, label: &str, icon, action| Entry { id, label: label.into(), icon, enabled: true, action: Some(action) };
    let line = |id| Entry { id, label: String::new(), icon: "", enabled: true, action: None };
    let paused = s.state == State::Paused;
    vec![
        on(1, i18n::t("Open Yatagarasu"), "yatagarasu", Action::Show("")),
        on(2, i18n::t("New message"), "mail-message-new", Action::Show("compose")),
        Entry {
            enabled: !paused && !s.checking && s.accounts > 0,
            ..on(3, if s.checking { i18n::t("Checking…") } else { i18n::t("Check for new mail") }, "view-refresh", Action::Check)
        },
        line(20),
        on(4, i18n::t("Inbox"), "mail-folder-inbox", Action::Show("inbox")),
        on(5, i18n::t("Drafts"), "document-edit", Action::Show("drafts")),
        on(6, i18n::t("Calendar"), "x-office-calendar", Action::Show("calendar")),
        line(21),
        Entry { id: 7, label: s.text(), icon: "", enabled: false, action: None },
        if paused {
            on(9, i18n::t("Resume background mail"), "media-playback-start", Action::Resume)
        } else {
            on(8, i18n::t("Pause background mail"), "media-playback-pause", Action::Pause)
        },
        on(10, i18n::t("Restart background mail"), "system-reboot", Action::Restart),
        line(22),
        on(11, i18n::t("Settings"), "preferences-system", Action::Show("settings")),
        // closing the window leaves the daemon running: this one says that it does not
        on(12, i18n::t("Quit and stop background mail"), "application-exit", Action::Quit),
    ]
}

fn text(v: impl Into<String>) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(v.into()))
}

impl Entry {
    fn properties(&self) -> PropMap {
        let mut p = PropMap::new();
        if self.label.is_empty() {
            p.insert("type".into(), text("separator"));
            return p;
        }
        // "_" marks an access key in these labels
        p.insert("label".into(), text(self.label.replace('_', "__")));
        p.insert("enabled".into(), Variant(Box::new(self.enabled)));
        p.insert("visible".into(), Variant(Box::new(true)));
        if !self.icon.is_empty() {
            p.insert("icon-name".into(), text(self.icon));
        }
        p
    }
}

/// `(ia{sv}av)`: id, properties, children
type Node = (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>);

fn layout(s: &Status, parent: i32, depth: i32) -> Option<Node> {
    let entries = menu(s);
    if parent != 0 {
        return entries.iter().find(|e| e.id == parent).map(|e| (e.id, e.properties(), vec![]));
    }
    let children = if depth == 0 {
        vec![]
    } else {
        entries.iter().map(|e| Variant(Box::new((e.id, e.properties(), Vec::<Variant<Box<dyn RefArg>>>::new())) as Box<dyn RefArg>)).collect()
    };
    Some((0, PropMap::from([("children-display".into(), text("submenu"))]), children))
}

// ---------- icon ----------

/// `(iiay)`: width, height, ARGB bytes
type Pixmap = (i32, i32, Vec<u8>);

fn decode(file: &[u8]) -> Option<(usize, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut rgba).ok()?;
    rgba.truncate(info.buffer_size());
    (info.width == info.height && info.color_type == png::ColorType::Rgba).then_some((info.width as usize, rgba))
}

/// The app's icon, with a mark in the corner when it is not simply running: shapes, not only colors.
fn draw(size: usize, rgba: &[u8], state: State) -> Pixmap {
    let mut out = Vec::with_capacity(rgba.len());
    // the mark: a disc in the lower right corner, a quarter of the icon in radius
    let r = size as f32 * 0.26;
    let center = size as f32 - r;
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = ((i % size) as f32 + 0.5 - center, (i / size) as f32 + 0.5 - center);
        let (mut c, mut a) = ([px[0], px[1], px[2]], px[3]);
        if state != State::Running {
            let grey = (0.3 * f32::from(c[0]) + 0.59 * f32::from(c[1]) + 0.11 * f32::from(c[2])) as u8;
            if state != State::Error {
                c = [grey; 3];
            }
            if state == State::Starting {
                a = (f32::from(a) * 0.6) as u8;
            }
        }
        if matches!(state, State::Paused | State::Error) && x.hypot(y) <= r {
            let (u, v) = (x.abs() / r, y / r);
            let sign = match state {
                State::Paused => (0.16..=0.44).contains(&u) && v.abs() <= 0.52,
                _ => u <= 0.16 && ((-0.62..=0.18).contains(&v) || (0.38..=0.68).contains(&v)),
            };
            let ground = if state == State::Paused { [70, 70, 78] } else { [208, 32, 48] };
            (c, a) = (if sign { [255; 3] } else { ground }, 255);
        }
        out.extend([a, c[0], c[1], c[2]]);
    }
    (size as i32, size as i32, out)
}

fn icons(state: State) -> Vec<Pixmap> {
    static SOURCES: OnceLock<Vec<(usize, Vec<u8>)>> = OnceLock::new();
    SOURCES
        .get_or_init(|| [&include_bytes!("../icons/32x32.png")[..], include_bytes!("../icons/64x64.png")].into_iter().filter_map(decode).collect())
        .iter()
        .map(|(size, rgba)| draw(*size, rgba, state))
        .collect()
}

// ---------- on the bus ----------

struct Shared {
    status: Status,
    revision: u32,
    /// lets the window come to the front on Wayland: given just before a click, good for once
    token: String,
}

/// One icon, for as long as the connection of the daemon lives.
pub struct Tray {
    shared: Arc<Mutex<Shared>>,
    name: String,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

const INTROSPECTION: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node><interface name="org.freedesktop.DBus.Properties"><method name="Get"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method><method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method></interface>"#;
const ITEM_XML: &str = r#"<interface name="org.kde.StatusNotifierItem"><property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/><property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/><property name="WindowId" type="i" access="read"/><property name="IconName" type="s" access="read"/><property name="IconPixmap" type="a(iiay)" access="read"/><property name="ToolTip" type="(sa(iiay)ss)" access="read"/><property name="ItemIsMenu" type="b" access="read"/><property name="Menu" type="o" access="read"/><method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method><method name="ProvideXdgActivationToken"><arg type="s" direction="in"/></method><signal name="NewTitle"/><signal name="NewIcon"/><signal name="NewToolTip"/><signal name="NewStatus"><arg type="s"/></signal></interface></node>"#;
const MENU_XML: &str = r#"<interface name="com.canonical.dbusmenu"><property name="Version" type="u" access="read"/><property name="Status" type="s" access="read"/><property name="TextDirection" type="s" access="read"/><property name="IconThemePath" type="as" access="read"/><method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method><method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method><method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method><method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method><method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method><method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method><method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method><signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal><signal name="ItemsPropertiesUpdated"><arg type="a(ia{sv})"/><arg type="a(ias)"/></signal></interface></node>"#;

fn item_properties(s: &Status) -> PropMap {
    let tooltip = (String::new(), Vec::<Pixmap>::new(), "Yatagarasu".to_string(), s.text());
    PropMap::from([
        ("Category".into(), text("Communications")),
        ("Id".into(), text("yatagarasu")),
        ("Title".into(), text("Yatagarasu")),
        ("Status".into(), text("Active")),
        ("WindowId".into(), Variant(Box::new(0i32) as Box<dyn RefArg>)),
        // empty: with a name the desktop would use the plain icon of its theme, without the marks
        ("IconName".into(), text("")),
        ("IconPixmap".into(), Variant(Box::new(icons(s.state)))),
        ("OverlayIconName".into(), text("")),
        ("AttentionIconName".into(), text("")),
        ("ToolTip".into(), Variant(Box::new(tooltip))),
        ("ItemIsMenu".into(), Variant(Box::new(false))),
        ("Menu".into(), Variant(Box::new(Path::from(MENU_PATH)))),
    ])
}

fn menu_properties() -> PropMap {
    PropMap::from([
        ("Version".into(), Variant(Box::new(3u32) as Box<dyn RefArg>)),
        ("Status".into(), text("normal")),
        ("TextDirection".into(), text("ltr")),
        ("IconThemePath".into(), Variant(Box::new(Vec::<String>::new()))),
    ])
}

/// Get, GetAll and Introspect, the same for both objects.
fn standard(msg: &Message, mut properties: PropMap, xml: &str) -> Option<Message> {
    Some(match msg.member()?.to_string().as_str() {
        "Introspect" => msg.method_return().append1(format!("{INTROSPECTION}{xml}")),
        "GetAll" => msg.method_return().append1(properties),
        "Get" => {
            let (_, name) = msg.read2::<String, String>().ok()?;
            match properties.remove(&name) {
                Some(value) => msg.method_return().append1(value),
                None => msg.error(&"org.freedesktop.DBus.Error.UnknownProperty".into(), c"No such property"),
            }
        }
        _ => return None,
    })
}

fn unknown(msg: &Message) -> Message {
    msg.error(&"org.freedesktop.DBus.Error.UnknownMethod".into(), c"Unknown method")
}

/// What a choice does: the action, and the token that came with the click.
type OnAction = Arc<dyn Fn(Action, String) + Send + Sync>;

impl Tray {
    /// Answers on the connection of the daemon and shows the icon, now or when a tray appears.
    pub fn start(conn: &Connection, status: Status, act: impl Fn(Action, String) + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared { status, revision: 1, token: String::new() }));
        let act: OnAction = Arc::new(act);
        {
            let (shared, act) = (shared.clone(), act.clone());
            conn.start_receive(
                MatchRule::new_method_call().with_path(ITEM_PATH),
                Box::new(move |msg: Message, c: &Connection| {
                    let _ = c.send(answer_item(&msg, &shared, &act));
                    true
                }),
            );
        }
        {
            let shared = shared.clone();
            conn.start_receive(
                MatchRule::new_method_call().with_path(MENU_PATH),
                Box::new(move |msg: Message, c: &Connection| {
                    let _ = c.send(answer_menu(&msg, &shared, &act));
                    true
                }),
            );
        }
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let _ = conn.request_name(&name, false, false, true);
        // the tray may start after the daemon (at login), and be restarted: each new one has to be told
        {
            let name = name.clone();
            let rule = format!("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{WATCHER}'");
            if conn.add_match_no_cb(&rule).is_ok() {
                conn.start_receive(
                    MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged").with_sender("org.freedesktop.DBus"),
                    Box::new(move |msg: Message, c: &Connection| {
                        if let Ok((who, _, owner)) = msg.read3::<String, String, String>()
                            && who == WATCHER
                            && !owner.is_empty()
                        {
                            register(c, &name);
                        }
                        true
                    }),
                );
            }
        }
        register(conn, &name);
        Self { shared, name }
    }

    /// Tells the desktop, if something changed.
    pub fn update(&self, conn: &Connection, status: Status) {
        let mut s = lock(&self.shared);
        if s.status == status {
            return;
        }
        let new_icon = s.status.state != status.state;
        s.status = status;
        s.revision = s.revision.wrapping_add(1);
        let signal = |path: &'static str, iface: &'static str, name: &'static str| Message::signal(&path.into(), &iface.into(), &name.into());
        if new_icon {
            let _ = conn.send(signal(ITEM_PATH, ITEM_IFACE, "NewIcon"));
        }
        let _ = conn.send(signal(ITEM_PATH, ITEM_IFACE, "NewToolTip"));
        let _ = conn.send(signal(MENU_PATH, MENU_IFACE, "LayoutUpdated").append2(s.revision, 0i32));
    }

    pub fn stop(&self, conn: &Connection) {
        let _ = conn.release_name(self.name.as_str());
    }
}

/// Without waiting for the answer: the tray may ask for the icon before it gives one.
fn register(conn: &Connection, name: &str) {
    if let Ok(mut msg) = Message::new_method_call(WATCHER, WATCHER_PATH, WATCHER, "RegisterStatusNotifierItem") {
        msg.set_no_reply(true);
        msg.set_auto_start(false);
        let _ = conn.send(msg.append1(name));
    }
}

/// Whether this desktop has a tray for these icons.
pub fn available(conn: &Connection) -> bool {
    conn.with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", Duration::from_secs(3))
        .method_call::<(bool,), _, _, _>("org.freedesktop.DBus", "NameHasOwner", (WATCHER,))
        .is_ok_and(|(yes,)| yes)
}

fn answer_item(msg: &Message, shared: &Mutex<Shared>, act: &OnAction) -> Message {
    let member = msg.member().map(|m| m.to_string()).unwrap_or_default();
    match member.as_str() {
        "Activate" | "SecondaryActivate" => {
            let token = std::mem::take(&mut lock(shared).token);
            act(Action::Show(""), token);
            msg.method_return()
        }
        "ProvideXdgActivationToken" => {
            lock(shared).token = msg.read1::<String>().unwrap_or_default();
            msg.method_return()
        }
        // the desktop draws the menu by itself
        "ContextMenu" | "Scroll" => msg.method_return(),
        _ => {
            let properties = item_properties(&lock(shared).status);
            standard(msg, properties, ITEM_XML).unwrap_or_else(|| unknown(msg))
        }
    }
}

fn answer_menu(msg: &Message, shared: &Mutex<Shared>, act: &OnAction) -> Message {
    let click = |id: i32, event: &str| {
        let mut s = lock(shared);
        let known = menu(&s.status).into_iter().find(|e| e.id == id);
        // the other button of a pair (pause/resume) may still be on screen: it is not a mistake, it is late
        let Some(e) = known else { return id == 8 || id == 9 };
        if event == "clicked" && e.enabled && let Some(action) = e.action {
            let token = std::mem::take(&mut s.token);
            drop(s);
            act(action, token);
        }
        true
    };
    let member = msg.member().map(|m| m.to_string()).unwrap_or_default();
    let bad = || msg.error(&"org.freedesktop.DBus.Error.InvalidArgs".into(), c"Invalid arguments");
    match member.as_str() {
        "GetLayout" => {
            let (Some(parent), Some(depth)) = msg.get2::<i32, i32>() else { return bad() };
            let s = lock(shared);
            match layout(&s.status, parent, depth) {
                Some(node) => msg.method_return().append2(s.revision, node),
                None => bad(),
            }
        }
        "GetGroupProperties" => {
            let Ok(ids) = msg.read1::<Vec<i32>>() else { return bad() };
            let entries = menu(&lock(shared).status);
            let list: Vec<(i32, PropMap)> = entries.iter().filter(|e| ids.is_empty() || ids.contains(&e.id)).map(|e| (e.id, e.properties())).collect();
            msg.method_return().append1(list)
        }
        "GetProperty" => {
            let Ok((id, name)) = msg.read2::<i32, String>() else { return bad() };
            let value = menu(&lock(shared).status).iter().find(|e| e.id == id).and_then(|e| e.properties().remove(&name));
            value.map_or_else(bad, |v| msg.method_return().append1(v))
        }
        "Event" => {
            let (Some(id), Some(event)) = msg.get2::<i32, String>() else { return bad() };
            if click(id, &event) { msg.method_return() } else { bad() }
        }
        "EventGroup" => {
            let Ok(events) = msg.read1::<Vec<(i32, String, Variant<Box<dyn RefArg>>, u32)>>() else { return bad() };
            let missing: Vec<i32> = events.iter().filter(|(id, event, ..)| !click(*id, event)).map(|(id, ..)| *id).collect();
            msg.method_return().append1(missing)
        }
        // the menu is always up to date
        "AboutToShow" => msg.method_return().append1(false),
        "AboutToShowGroup" => msg.method_return().append2(Vec::<i32>::new(), Vec::<i32>::new()),
        _ => standard(msg, menu_properties(), MENU_XML).unwrap_or_else(|| unknown(msg)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(paused: bool, health: &[(&str, bool)]) -> Status {
        let accounts = [("a".to_string(), "Alex".to_string()), ("b".to_string(), "Studio_1".to_string())];
        let health: Vec<_> = health.iter().map(|(id, ok)| (id.to_string(), *ok)).collect();
        Status::of(paused, false, &accounts, &health)
    }

    #[test]
    fn the_state_comes_from_the_watchers() {
        assert_eq!(status(false, &[]).state, State::Starting);
        assert_eq!(status(false, &[("a", true)]).state, State::Starting);
        assert_eq!(status(false, &[("a", true), ("b", true)]).state, State::Running);
        let off = status(false, &[("a", true), ("b", false)]);
        assert_eq!((off.state, off.text().as_str()), (State::Error, "Not connected: Studio_1"));
        assert_eq!(status(true, &[("b", false)]).state, State::Paused);
        assert_eq!(Status::of(false, false, &[], &[]).state, State::Running);
    }

    #[test]
    fn the_menu_follows_the_state() {
        let actions = |s: &Status| menu(s).into_iter().filter(|e| e.enabled).filter_map(|e| e.action).collect::<Vec<_>>();
        let running = actions(&status(false, &[("a", true), ("b", true)]));
        assert!(running.contains(&Action::Pause) && running.contains(&Action::Check) && !running.contains(&Action::Resume));
        let paused = actions(&status(true, &[]));
        assert!(paused.contains(&Action::Resume) && !paused.contains(&Action::Pause) && !paused.contains(&Action::Check));
        // ids are unique, and an underscore in a name is not an access key
        let off = menu(&status(false, &[("a", true), ("b", false)]));
        let mut ids: Vec<_> = off.iter().map(|e| e.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), off.len());
        let line = off.iter().find(|e| e.id == 7).unwrap().properties();
        assert_eq!(line["label"].0.as_str(), Some("Not connected: Studio__1"));
    }

    #[test]
    fn every_state_has_its_own_icon() {
        let all = [State::Starting, State::Running, State::Paused, State::Error].map(icons);
        for (i, set) in all.iter().enumerate() {
            assert_eq!(set.iter().map(|(w, h, d)| (*w, *h, d.len())).collect::<Vec<_>>(), [(32, 32, 32 * 32 * 4), (64, 64, 64 * 64 * 4)]);
            assert!(all.iter().skip(i + 1).all(|other| other != set));
        }
    }
}
