//! Calendar over CalDAV (RFC 4791) for the same accounts as the mail.
//!
//! - iCloud: `caldav.icloud.com`, with the app-specific password already used for IMAP.
//! - Google: with an app password, the classic CalDAV endpoint
//!   (`www.google.com/calendar/dav/…`); with OAuth sign-in the v2 endpoint,
//!   which needs the Calendar permission.
//! - Other providers: standard `/.well-known/caldav` discovery on the domain
//!   of the address (Fastmail, mailbox.org, Nextcloud…).
//!
//! Not every server expands recurrences (Google ignores `<expand>`): the
//! occurrences are computed here, in the event's time zone (`recur`).

pub mod dav;
mod ical;
mod recur;
mod xml;

use crate::{
    config::{self, Account, AuthKind},
    oauth,
};
use dav::{Auth, Cred};
use ical::{Component, Prop, When};
use jiff::{civil::DateTime, tz::TimeZone, SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    pub account: String,
    /// URL of the collection: identifies the calendar
    pub url: String,
    pub name: String,
    /// `#rrggbb` if the server provides one
    pub color: Option<String>,
    pub read_only: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// unique even among occurrences of the same series
    pub id: String,
    pub account: String,
    pub calendar: String,
    /// .ics resource on the server
    pub href: String,
    pub etag: Option<String>,
    pub uid: String,
    pub title: String,
    pub location: Option<String>,
    pub notes: Option<String>,
    /// Unix milliseconds; for all-day events local midnight
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub recurring: bool,
    /// original start of this occurrence (for "delete only this one")
    pub occurrence: i64,
    /// `URL` property of the event (event page)
    pub url: Option<String>,
    /// video call link provided by the server (Google Meet, Teams…)
    pub conference: Option<String>,
    pub organizer: Option<Person>,
    pub attendees: Vec<Person>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub name: Option<String>,
    pub email: Option<String>,
    /// accepted | declined | tentative | pending
    pub status: Option<String>,
}

/// Past this number attendees are not useful in the popover (company-wide lists).
const MAX_ATTENDEES: usize = 100;

fn person(p: &Prop) -> Option<Person> {
    let v = p.value.trim();
    let email = v
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("mailto:"))
        .map(|_| v[7..].trim().to_string())
        .filter(|e| e.contains('@') && e.len() <= 320);
    let name = p.param("CN").map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && n.len() <= 200);
    if email.is_none() && name.is_none() {
        return None;
    }
    let status = p.param("PARTSTAT").map(|s| {
        match s.to_ascii_uppercase().as_str() {
            "ACCEPTED" => "accepted",
            "DECLINED" => "declined",
            "TENTATIVE" => "tentative",
            _ => "pending",
        }
        .to_string()
    });
    Some(Person { name, email, status })
}

/// Web links only: anything else (e.g. `javascript:`) never reaches the UI.
fn web_url(s: &str) -> Option<String> {
    let s = s.trim();
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")).then(|| s.to_string()).filter(|s| s.len() <= 2048)
}

struct Details {
    url: Option<String>,
    conference: Option<String>,
    organizer: Option<Person>,
    attendees: Vec<Person>,
}

fn details(ev: &Component) -> Details {
    let conference = ["X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGCONFLINK", "CONFERENCE"]
        .iter()
        .find_map(|n| ev.props_named(n).find_map(|p| web_url(&ical::unescape(&p.value))));
    let attendees = ev
        .props_named("ATTENDEE")
        // booked rooms and resources are not people
        .filter(|p| !p.param("CUTYPE").is_some_and(|c| c.eq_ignore_ascii_case("ROOM") || c.eq_ignore_ascii_case("RESOURCE")))
        .filter_map(person)
        .take(MAX_ATTENDEES)
        .collect();
    Details {
        url: ev.prop("URL").and_then(|p| web_url(&ical::unescape(&p.value))),
        conference,
        organizer: ev.prop("ORGANIZER").and_then(person),
        attendees,
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct EventDraft {
    pub title: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub notes: String,
    pub all_day: bool,
    /// `YYYY-MM-DD` (all day) or `YYYY-MM-DDTHH:MM` (local time)
    pub start: String,
    /// for all-day events, the last day included
    pub end: String,
    /// `None` = unchanged; `""` = none; otherwise DAILY | WEEKLY | MONTHLY | YEARLY
    pub repeat: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AccountError {
    pub account: String,
    pub message: String,
}

fn local_tz() -> TimeZone {
    TimeZone::system()
}

// ---------- account → server ----------

enum Start {
    Url(String),
    /// no calendar for this account (unknown provider without CalDAV)
    None,
}

fn start_url(a: &Account) -> Start {
    let host = a.imap_host.to_ascii_lowercase();
    let email = a.email.trim();
    if host.ends_with("gmail.com") || host.ends_with("googlemail.com") {
        return Start::Url(if a.auth == AuthKind::Oauth2 {
            format!("https://apidata.googleusercontent.com/caldav/v2/{email}/user")
        } else {
            format!("https://www.google.com/calendar/dav/{email}/user/")
        });
    }
    if host.ends_with("mail.me.com") || host.contains("icloud.com") {
        return Start::Url("https://caldav.icloud.com/".into());
    }
    match email.rsplit_once('@') {
        Some((_, domain)) if !domain.is_empty() => Start::Url(format!("https://{domain}/.well-known/caldav")),
        _ => Start::None,
    }
}

/// Domains the account's credentials may be sent to: those of the mail
/// provider, not the domain of the address (which may be someone else's
/// website).
fn provider_sites(a: &Account) -> Vec<String> {
    let host = a.imap_host.to_ascii_lowercase();
    if host.ends_with("gmail.com") || host.ends_with("googlemail.com") {
        return vec!["google.com".into(), "googleusercontent.com".into()];
    }
    if host.ends_with("mail.me.com") || host.contains("icloud.com") {
        return vec!["icloud.com".into()];
    }
    vec![dav::site_of(&host)]
}

fn auth_for(a: &Account) -> Result<Auth, String> {
    let cred = if a.auth == AuthKind::Oauth2 {
        Cred::Bearer(oauth::access_token(a)?)
    } else {
        let user = if a.username.trim().is_empty() { a.email.clone() } else { a.username.clone() };
        Cred::Basic { user, password: config::secret_for(a)? }
    };
    Ok(Auth { cred, sites: provider_sites(a) })
}

/// The href comes from the UI: it must be a resource inside one of the
/// calendars discovered for that account (same server, path inside it).
fn owned_calendar(a: &Account, href: &str) -> Result<Calendar, String> {
    let inside = |cal: &str| {
        let (Ok(h), Ok(c)) = (url::Url::parse(href), url::Url::parse(cal)) else { return false };
        let base = if c.path().ends_with('/') { c.path().to_string() } else { format!("{}/", c.path()) };
        h.scheme() == c.scheme()
            && h.host_str() == c.host_str()
            && h.port_or_known_default() == c.port_or_known_default()
            && h.path().len() > base.len()
            && h.path().starts_with(&base)
    };
    calendars_of(a, false)?
        .into_iter()
        .find(|c| inside(&c.url))
        .ok_or_else(|| tr!("The event does not belong to this account's calendars"))
}

fn writable_calendar(a: &Account, href: &str) -> Result<(), String> {
    if owned_calendar(a, href)?.read_only {
        return Err(tr!("This calendar is read-only"));
    }
    Ok(())
}

fn account(id: &str) -> Result<Account, String> {
    config::load().account(id).cloned()
}

// ---------- calendar discovery ----------

const PF_PRINCIPAL: &str = r#"<d:propfind xmlns:d="DAV:"><d:prop><d:current-user-principal/></d:prop></d:propfind>"#;
const PF_HOME: &str = r#"<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><c:calendar-home-set/></d:prop></d:propfind>"#;
const PF_CALENDARS: &str = r#"<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:a="http://apple.com/ns/ical/"><d:prop><d:resourcetype/><d:displayname/><a:calendar-color/><c:supported-calendar-component-set/><d:current-user-privilege-set/></d:prop></d:propfind>"#;

/// `<href>` inside the `prop` property of the first successful response.
fn href_prop(resp: &dav::Resp, prop: &str) -> Result<Option<String>, String> {
    if resp.status != 207 {
        return Ok(None);
    }
    let doc = xml::parse(&resp.body)?;
    Ok(doc.find(prop).and_then(|p| p.find("href")).map(|h| dav::join(&resp.url, h.trimmed())))
}

/// Successful properties (propstat with status 200) of a `<response>`.
fn ok_props(r: &xml::Node) -> Vec<&xml::Node> {
    r.children_named("propstat")
        .filter(|ps| ps.child("status").is_none_or(|s| s.trimmed().contains(" 200")))
        .filter_map(|ps| ps.child("prop"))
        .flat_map(|p| p.children.iter())
        .collect()
}

fn discover(account_id: &str, auth: &Auth, start: &str) -> Result<Vec<Calendar>, String> {
    let r = dav::propfind(auth, start, "0", PF_PRINCIPAL)?;
    if r.status == 404 {
        return Ok(vec![]); // no CalDAV on this domain
    }
    if r.status == 403 && matches!(auth.cred, Cred::Bearer(_)) {
        return Err(tr!("Google does not grant access to the calendar: sign in again from the account (the Calendar permission is needed) and enable “CalDAV API” in the Google Cloud project"));
    }
    if r.status != 207 {
        return Err(tr!("The calendar server answered {0}", r.status));
    }
    // Google (classic endpoint) does not give the principal: ask for the home at the same address
    let principal = href_prop(&r, "current-user-principal")?.unwrap_or_else(|| r.url.clone());
    let r = dav::propfind(auth, &principal, "0", PF_HOME)?;
    let Some(home) = href_prop(&r, "calendar-home-set")? else {
        return Err(tr!("The server does not say where the calendars are"));
    };
    let r = dav::propfind(auth, &home, "1", PF_CALENDARS)?;
    if r.status != 207 {
        return Err(tr!("Calendar list: the server answered {0}", r.status));
    }
    let doc = xml::parse(&r.body)?;
    let mut out = Vec::new();
    for resp in doc.children_named("response") {
        let Some(href) = resp.child("href") else { continue };
        let props = ok_props(resp);
        let get = |n: &str| props.iter().copied().find(|p| p.name == n);
        let is_calendar = get("resourcetype").is_some_and(|rt| rt.child("calendar").is_some());
        // without the list of components assume it accepts events
        let events = get("supported-calendar-component-set")
            .is_none_or(|s| s.children_named("comp").any(|c| c.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("VEVENT"))));
        if !is_calendar || !events {
            continue;
        }
        let url = dav::join(&r.url, href.trimmed());
        let name = get("displayname").map(|n| n.trimmed().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
            url.trim_end_matches('/').rsplit('/').next().map(str::to_string).unwrap_or_else(|| tr!("Calendar"))
        });
        // no privileges = try to write; present without write = read-only
        let read_only = get("current-user-privilege-set").is_some_and(|set| {
            !set.children_named("privilege").any(|p| p.children.iter().any(|c| matches!(c.name.as_str(), "write" | "write-content" | "all")))
        });
        // `#rrggbb` or `#rrggbbaa`: keep only the first six hex digits
        let color = get("calendar-color")
            .and_then(|c| c.trimmed().get(..7))
            .filter(|c| c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_string);
        out.push(Calendar { account: account_id.to_string(), url, name, color, read_only });
    }
    Ok(out)
}

type CalCache = Mutex<HashMap<String, (Instant, Vec<Calendar>)>>;

fn calendars_cache() -> &'static CalCache {
    static C: OnceLock<CalCache> = OnceLock::new();
    C.get_or_init(Default::default)
}

const DISCOVERY_TTL: Duration = Duration::from_secs(30 * 60);

/// Calendars of an account (discovery remembered for 30 minutes).
fn calendars_of(a: &Account, force: bool) -> Result<Vec<Calendar>, String> {
    if !force
        && let Some((at, list)) = calendars_cache().lock().unwrap().get(&a.id)
        && at.elapsed() < DISCOVERY_TTL
    {
        return Ok(list.clone());
    }
    let list = match start_url(a) {
        Start::Url(u) => discover(&a.id, &auth_for(a)?, &u).or_else(|e| {
            // any domain without CalDAV: not an error to show
            if u.contains("/.well-known/") { Ok(vec![]) } else { Err(e) }
        })?,
        Start::None => vec![],
    };
    calendars_cache().lock().unwrap().insert(a.id.clone(), (Instant::now(), list.clone()));
    Ok(list)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CalendarList {
    pub calendars: Vec<Calendar>,
    pub errors: Vec<AccountError>,
}

/// Calendars of every account with credentials, queried in parallel.
pub fn list(force: bool) -> CalendarList {
    let accounts: Vec<Account> = config::load().accounts.into_iter().filter(config::has_secret).collect();
    let results: Vec<(String, Result<Vec<Calendar>, String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = accounts.iter().map(|a| (a.id.clone(), s.spawn(move || calendars_of(a, force)))).collect();
        handles.into_iter().map(|(id, h)| (id, h.join().unwrap_or_else(|_| Err(tr!("Internal error"))))).collect()
    });
    let mut out = CalendarList { calendars: vec![], errors: vec![] };
    for (account, r) in results {
        match r {
            Ok(c) => out.calendars.extend(c),
            Err(message) => out.errors.push(AccountError { account, message }),
        }
    }
    out
}

// ---------- reading events ----------

fn report_body(from: Timestamp, to: Timestamp) -> String {
    format!(
        r#"<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:getetag/><c:calendar-data/></d:prop><c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"><c:time-range start="{}" end="{}"/></c:comp-filter></c:comp-filter></c:filter></c:calendar-query>"#,
        ical::fmt_utc(from),
        ical::fmt_utc(to)
    )
}

fn ms(ts: Timestamp) -> i64 {
    ts.as_millisecond()
}

/// Local midnight of a day (for all-day events).
fn local_midnight(d: jiff::civil::Date, local: &TimeZone) -> Timestamp {
    d.to_zoned_datetime(local.clone()).map(|z| z.timestamp()).unwrap_or_default()
}

/// Key of an occurrence: start instant (local midnight for all-day events).
fn occurrence_key(w: &When, local: &TimeZone) -> i64 {
    match w {
        When::Date(d) => ms(local_midnight(*d, local)),
        _ => ms(w.timestamp(local)),
    }
}

struct Timing {
    start: When,
    all_day: bool,
    tz: TimeZone,
    /// duration: days for all-day events, otherwise exact
    days: i64,
    exact: SignedDuration,
}

fn timing(ev: &Component, local: &TimeZone) -> Option<Timing> {
    let start = ical::when(ev.prop("DTSTART")?)?;
    let all_day = start.is_date();
    let tz = start.zone(local);
    let end = ev.prop("DTEND").and_then(ical::when);
    let (mut days, mut exact) = (0, SignedDuration::ZERO);
    match (&start, end) {
        (When::Date(s), Some(When::Date(e))) => days = (e - *s).get_days().into(),
        (_, Some(e)) if !all_day => exact = e.timestamp(local).duration_since(start.timestamp(local)),
        _ => {
            if let Some((d, secs)) = ev.prop("DURATION").and_then(|p| ical::parse_duration(&p.value)) {
                days = d;
                exact = SignedDuration::from_secs(d * 86_400 + secs);
            }
        }
    }
    if all_day {
        days = days.max(1);
    }
    Some(Timing { start, all_day, tz, days, exact: exact.max(SignedDuration::ZERO) })
}

/// Start and end (ms) of an occurrence starting at date/time `civil` in the event's time zone.
fn span(t: &Timing, civil: DateTime, local: &TimeZone) -> (i64, i64) {
    if t.all_day {
        let d = civil.date();
        let end = d.checked_add(t.days.days()).unwrap_or(d);
        (ms(local_midnight(d, local)), ms(local_midnight(end, local)))
    } else {
        let s = t.tz.to_ambiguous_zoned_datetime(civil).compatible().map(|z| z.timestamp()).unwrap_or_default();
        (ms(s), ms(s.checked_add(t.exact).unwrap_or(s)))
    }
}

fn cancelled(ev: &Component) -> bool {
    ev.prop("STATUS").is_some_and(|s| s.value.trim().eq_ignore_ascii_case("CANCELLED"))
}

struct Resource<'a> {
    account: &'a str,
    calendar: &'a str,
    href: &'a str,
    etag: Option<&'a str>,
}

/// Occurrences of an .ics resource that touch the range [from, to).
fn expand(ics: &str, res: &Resource, from: Timestamp, to: Timestamp, local: &TimeZone) -> Vec<Event> {
    let Ok(cals) = ical::parse(ics) else { return vec![] };
    let events: Vec<&Component> = cals.iter().flat_map(|c| c.children.iter()).filter(|c| c.name == "VEVENT").collect();
    // individually modified occurrences: UID → replaced keys
    let mut overridden: HashMap<String, HashSet<i64>> = HashMap::new();
    for ev in &events {
        if let (Some(uid), Some(rid)) = (ev.prop("UID"), ev.prop("RECURRENCE-ID").and_then(ical::when)) {
            overridden.entry(uid.value.clone()).or_default().insert(occurrence_key(&rid, local));
        }
    }
    let (from_ms, to_ms) = (ms(from), ms(to));
    let overlaps = |s: i64, e: i64| s < to_ms && (e > from_ms || (e == s && s >= from_ms));
    let mut out = Vec::new();
    for ev in events {
        if cancelled(ev) {
            continue;
        }
        let Some(t) = timing(ev, local) else { continue };
        let uid = ev.prop("UID").map(|p| p.value.clone()).unwrap_or_else(|| res.href.to_string());
        let info = details(ev);
        let make = |start: i64, end: i64, occurrence: i64, recurring: bool| Event {
            id: format!("{}#{occurrence}", res.href),
            account: res.account.to_string(),
            calendar: res.calendar.to_string(),
            href: res.href.to_string(),
            etag: res.etag.map(str::to_string),
            uid: uid.clone(),
            title: ev.text("SUMMARY").unwrap_or_else(|| tr!("(untitled)")),
            location: ev.text("LOCATION"),
            notes: ev.text("DESCRIPTION"),
            start,
            end,
            all_day: t.all_day,
            recurring,
            occurrence,
            url: info.url.clone(),
            conference: info.conference.clone(),
            organizer: info.organizer.clone(),
            attendees: info.attendees.clone(),
        };
        // modified occurrence: stands on its own, with its original key
        if let Some(rid) = ev.prop("RECURRENCE-ID").and_then(ical::when) {
            let (s, e) = span(&t, t.start.civil(local), local);
            if overlaps(s, e) {
                out.push(make(s, e, occurrence_key(&rid, local), true));
            }
            continue;
        }
        let rule = ev.prop("RRULE").and_then(|p| recur::parse(&p.value));
        let start_civil = t.start.civil(local);
        let starts: Vec<DateTime> = match &rule {
            None => vec![start_civil],
            Some(rule) => {
                let until = rule.until.as_deref().and_then(|u| ical::parse_value(u, None, false)).map(|u| match u {
                    When::Utc(ts) => ts.to_zoned_datetime(t.tz.clone()).datetime(),
                    When::Date(d) => d.to_datetime(jiff::civil::Time::MAX),
                    other => other.civil(local),
                });
                // start a bit earlier: a long event that began yesterday can touch today
                let back = SignedDuration::from_secs(t.days.max(1) * 86_400).max(t.exact) + SignedDuration::from_hours(48);
                let civil_of = |ts: Timestamp| ts.to_zoned_datetime(t.tz.clone()).datetime();
                let from_c = civil_of(from.checked_sub(back).unwrap_or(from));
                let to_c = civil_of(to.checked_add(SignedDuration::from_hours(48)).unwrap_or(to));
                let mut v = recur::occurrences(rule, start_civil, until, from_c, to_c);
                for p in ev.props_named("RDATE") {
                    v.extend(ical::when_list(p).iter().map(|w| match w {
                        When::Utc(ts) => civil_of(*ts),
                        other => other.civil(local),
                    }));
                }
                v
            }
        };
        let exdates: HashSet<i64> = ev.props_named("EXDATE").flat_map(ical::when_list).map(|w| occurrence_key(&w, local)).collect();
        let skip = overridden.get(&uid);
        let recurring = rule.is_some();
        for civil in starts {
            let key = if t.all_day {
                ms(local_midnight(civil.date(), local))
            } else {
                ms(t.tz.to_ambiguous_zoned_datetime(civil).compatible().map(|z| z.timestamp()).unwrap_or_default())
            };
            if exdates.contains(&key) || (recurring && skip.is_some_and(|s| s.contains(&key))) {
                continue;
            }
            let (s, e) = span(&t, civil, local);
            if overlaps(s, e) {
                out.push(make(s, e, key, recurring));
            }
        }
    }
    out.sort_by_key(|e| (e.start, e.end));
    out
}

fn events_of(cal: &Calendar, auth: &Auth, from: Timestamp, to: Timestamp, local: &TimeZone) -> Result<Vec<Event>, String> {
    let r = dav::request(
        auth,
        "REPORT",
        &cal.url,
        &[("Depth", "1"), ("Content-Type", "application/xml; charset=utf-8")],
        Some(&report_body(from, to)),
    )?;
    if r.status == 403 || r.status == 404 {
        return Ok(vec![]); // collection not readable (e.g. shared invitations): skip it
    }
    if r.status != 207 {
        return Err(tr!("“{0}”: the server answered {1}", cal.name, r.status));
    }
    let doc = xml::parse(&r.body)?;
    let mut out = Vec::new();
    for resp in doc.children_named("response") {
        let Some(href) = resp.child("href") else { continue };
        let props = ok_props(resp);
        let Some(data) = props.iter().find(|p| p.name == "calendar-data") else { continue };
        let etag = props.iter().find(|p| p.name == "getetag").map(|e| e.trimmed().to_string());
        let href = dav::join(&r.url, href.trimmed());
        let res = Resource { account: &cal.account, calendar: &cal.url, href: &href, etag: etag.as_deref() };
        out.extend(expand(&data.text, &res, from, to, local));
    }
    Ok(out)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EventList {
    pub events: Vec<Event>,
    pub errors: Vec<AccountError>,
}

/// Events of every calendar between `from` and `to` (ms), in parallel per calendar.
pub fn events(from_ms: i64, to_ms: i64) -> EventList {
    let from = Timestamp::from_millisecond(from_ms).unwrap_or_default();
    let to = Timestamp::from_millisecond(to_ms).unwrap_or_default();
    let local = local_tz();
    let listed = list(false);
    let mut errors = listed.errors;
    let accounts: HashMap<String, Account> = config::load().accounts.into_iter().map(|a| (a.id.clone(), a)).collect();
    let results: Vec<(String, Result<Vec<Event>, String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = listed
            .calendars
            .iter()
            .filter_map(|c| accounts.get(&c.account).map(|a| (c, a)))
            .map(|(c, a)| {
                let local = &local;
                (c.account.clone(), s.spawn(move || events_of(c, &auth_for(a)?, from, to, local)))
            })
            .collect();
        handles.into_iter().map(|(id, h)| (id, h.join().unwrap_or_else(|_| Err(tr!("Internal error"))))).collect()
    });
    let mut events = Vec::new();
    for (account, r) in results {
        match r {
            Ok(v) => events.extend(v),
            Err(message) => errors.push(AccountError { account, message }),
        }
    }
    events.sort_by_key(|e| (e.start, e.end));
    EventList { events, errors }
}

// ---------- writing ----------

fn now_utc() -> String {
    ical::fmt_utc(Timestamp::now())
}

/// Form dates/times in the local time zone.
fn draft_times(d: &EventDraft, local: &TimeZone) -> Result<(When, When), String> {
    let bad = || tr!("Invalid date or time");
    if d.all_day {
        let s: jiff::civil::Date = d.start.get(..10).ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let e: jiff::civil::Date = d.end.get(..10).ok_or_else(bad)?.parse().map_err(|_| bad())?;
        // DTEND is exclusive: the day after the last one included
        let e = e.max(s).checked_add(1.day()).map_err(|_| bad())?;
        return Ok((When::Date(s), When::Date(e)));
    }
    let s: DateTime = d.start.parse().map_err(|_| bad())?;
    let e: DateTime = d.end.parse().map_err(|_| bad())?;
    let e = if e < s { s } else { e };
    let id = local.iana_name().unwrap_or("UTC").to_string();
    Ok((When::Zoned(s, id.clone()), When::Zoned(e, id)))
}

fn when_prop(name: &str, w: &When, local: &TimeZone) -> Prop {
    match w {
        When::Date(d) => ical::date_prop(name, *d),
        When::Zoned(dt, _) | When::Floating(dt) => match local.to_ambiguous_zoned_datetime(*dt).compatible() {
            Ok(z) => ical::time_prop(name, &z),
            Err(_) => Prop::new(name, ical::fmt_datetime(*dt)),
        },
        When::Utc(ts) => Prop::new(name, ical::fmt_utc(*ts)),
    }
}

/// Adds the definition of the time zone in use to the VCALENDAR, if missing.
fn ensure_vtimezone(cal: &mut Component, ev_name: &str) {
    let used: HashSet<String> = cal
        .children
        .iter()
        .filter(|c| c.name == ev_name)
        .flat_map(|c| c.props.iter())
        .filter_map(|p| p.param("TZID").map(str::to_string))
        .collect();
    for id in used {
        let defined = cal.children.iter().any(|c| c.name == "VTIMEZONE" && c.prop("TZID").is_some_and(|p| p.value == id));
        if defined {
            continue;
        }
        let Ok(tz) = TimeZone::get(&id) else { continue };
        if let Some(vt) = ical::vtimezone(&tz, ZonedDateTime::now().year()) {
            cal.children.insert(0, vt);
        }
    }
}

fn set_repeat(ev: &mut Component, repeat: &str) {
    ev.remove("RRULE");
    if repeat.is_empty() {
        ev.remove("RDATE");
        ev.remove("EXDATE");
    } else if matches!(repeat, "DAILY" | "WEEKLY" | "MONTHLY" | "YEARLY") {
        ev.set(Prop::new("RRULE", format!("FREQ={repeat}")));
    }
}

fn touch(ev: &mut Component) {
    let now = now_utc();
    ev.set(Prop::new("DTSTAMP", now.clone()));
    ev.set(Prop::new("LAST-MODIFIED", now));
}

fn new_uid() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(format!("{}@yatagarasu", b.iter().map(|x| format!("{x:02x}")).collect::<String>()))
}

fn calendar_of(a: &Account, url: &str) -> Result<Calendar, String> {
    calendars_of(a, false)?
        .into_iter()
        .find(|c| c.url == url)
        .ok_or_else(|| tr!("Calendar not found"))
}

fn put(auth: &Auth, href: &str, cal: &Component, condition: (&str, &str)) -> Result<(), String> {
    let body = cal.serialize();
    let r = dav::request(auth, "PUT", href, &[("Content-Type", "text/calendar; charset=utf-8"), condition], Some(&body))?;
    match r.status {
        200..=299 => Ok(()),
        412 => Err(tr!("The event was changed elsewhere in the meantime: reload the calendar and try again")),
        403 => Err(tr!("The server does not allow changes to this calendar")),
        s => Err(tr!("Save failed: the server answered {0}{1}", s, short(&r.body))),
    }
}

fn short(body: &str) -> String {
    let t: String = body.chars().filter(|c| !c.is_control()).take(160).collect();
    if t.trim().is_empty() { String::new() } else { format!(" ({})", t.trim()) }
}

/// New event in calendar `calendar_url`.
pub fn create(account_id: &str, calendar_url: &str, d: &EventDraft) -> Result<(), String> {
    let a = account(account_id)?;
    let cal_info = calendar_of(&a, calendar_url)?;
    if cal_info.read_only {
        return Err(tr!("This calendar is read-only"));
    }
    let local = local_tz();
    let (s, e) = draft_times(d, &local)?;
    let uid = new_uid()?;
    let mut ev = Component::new("VEVENT");
    ev.props.push(Prop::new("UID", uid.clone()));
    ev.props.push(Prop::new("CREATED", now_utc()));
    touch(&mut ev);
    ev.props.push(Prop::new("SEQUENCE", "0"));
    ev.set_text("SUMMARY", d.title.trim());
    ev.set_text("LOCATION", &d.location);
    ev.set_text("DESCRIPTION", &d.notes);
    ev.set(when_prop("DTSTART", &s, &local));
    ev.set(when_prop("DTEND", &e, &local));
    if let Some(r) = d.repeat.as_deref().filter(|r| !r.is_empty()) {
        set_repeat(&mut ev, r);
    }
    let mut cal = Component::new("VCALENDAR");
    cal.props.push(Prop::new("VERSION", "2.0"));
    cal.props.push(Prop::new("PRODID", "-//Yatagarasu//Calendar//EN"));
    cal.props.push(Prop::new("CALSCALE", "GREGORIAN"));
    cal.children.push(ev);
    ensure_vtimezone(&mut cal, "VEVENT");
    let file: String = uid.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let href = dav::join(&format!("{}/", cal_info.url.trim_end_matches('/')), &format!("{file}.ics"));
    put(&auth_for(&a)?, &href, &cal, ("If-None-Match", "*"))
}

/// Current resource from the server (text and etag).
fn fetch(auth: &Auth, href: &str) -> Result<(Vec<Component>, Option<String>), String> {
    let r = dav::request(auth, "GET", href, &[], None)?;
    if r.status == 404 {
        return Err(tr!("The event no longer exists on the server: reload the calendar"));
    }
    if !r.ok() {
        return Err(tr!("Could not read the event: the server answered {0}", r.status));
    }
    Ok((ical::parse(&r.body)?, r.etag))
}

fn master_mut(cals: &mut [Component]) -> Option<&mut Component> {
    cals.iter_mut()
        .flat_map(|c| c.children.iter_mut())
        .find(|c| c.name == "VEVENT" && c.prop("RECURRENCE-ID").is_none())
}

/// Edits an event. For a series the change applies to the whole series: times
/// and duration move by the same difference made on the open occurrence
/// (`occurrence`), without moving the series back to that date.
pub fn update(account_id: &str, href: &str, etag: Option<&str>, occurrence: Option<i64>, d: &EventDraft) -> Result<(), String> {
    let a = account(account_id)?;
    writable_calendar(&a, href)?;
    let auth = auth_for(&a)?;
    let local = local_tz();
    let (mut cals, server_etag) = fetch(&auth, href)?;
    let cal = cals.iter_mut().find(|c| c.name == "VCALENDAR").ok_or_else(|| tr!("Invalid event on the server"))?;
    let ev = master_mut(std::slice::from_mut(cal)).ok_or_else(|| tr!("Invalid event on the server"))?;
    let (s, e) = draft_times(d, &local)?;
    let recurring = ev.prop("RRULE").is_some();
    if recurring && let (Some(occ), Some(t)) = (occurrence, timing(ev, &local)) {
        // shift relative to the open occurrence, applied to the start of the series
        let was_all_day = t.all_day;
        let new_start = occurrence_key(&s, &local);
        if was_all_day == d.all_day {
            let shift = SignedDuration::from_millis(new_start - occ);
            let first = t.start.civil(&local);
            let moved = if d.all_day {
                let days = (shift.as_secs() as f64 / 86_400.0).round() as i64;
                When::Date(first.date().checked_add(days.days()).unwrap_or(first.date()))
            } else {
                let z = t.tz.to_ambiguous_zoned_datetime(first).compatible().map_err(|e| e.to_string())?;
                let z = z.checked_add(shift).map_err(|e| e.to_string())?.with_time_zone(local.clone());
                When::Zoned(z.datetime(), local.iana_name().unwrap_or("UTC").to_string())
            };
            let length = occurrence_key(&e, &local) - new_start;
            let end = match &moved {
                When::Date(dd) => When::Date(dd.checked_add(((length as f64 / 86_400_000.0).round() as i64).max(1).days()).unwrap_or(*dd)),
                When::Zoned(dt, id) => When::Zoned(
                    dt.checked_add(SignedDuration::from_millis(length.max(0))).unwrap_or(*dt),
                    id.clone(),
                ),
                other => other.clone(),
            };
            ev.set(when_prop("DTSTART", &moved, &local));
            ev.set(when_prop("DTEND", &end, &local));
        } else {
            return Err(tr!("A series cannot switch between “all day” and a time: create a new event"));
        }
    } else {
        ev.set(when_prop("DTSTART", &s, &local));
        ev.set(when_prop("DTEND", &e, &local));
    }
    ev.remove("DURATION");
    ev.set_text("SUMMARY", d.title.trim());
    ev.set_text("LOCATION", &d.location);
    ev.set_text("DESCRIPTION", &d.notes);
    if let Some(r) = d.repeat.as_deref() {
        set_repeat(ev, r);
    }
    let seq = ev.prop("SEQUENCE").and_then(|p| p.value.trim().parse::<u32>().ok()).unwrap_or(0);
    ev.set(Prop::new("SEQUENCE", (seq + 1).to_string()));
    touch(ev);
    ensure_vtimezone(cal, "VEVENT");
    let tag = etag.map(str::to_string).or(server_etag).ok_or_else(|| tr!("The server does not provide the event's etag"))?;
    put(&auth, href, cal, ("If-Match", &tag))
}

/// Deletes an event; with `occurrence` only that occurrence of the series (EXDATE).
pub fn delete(account_id: &str, href: &str, etag: Option<&str>, occurrence: Option<i64>) -> Result<(), String> {
    let a = account(account_id)?;
    writable_calendar(&a, href)?;
    let auth = auth_for(&a)?;
    let Some(occ) = occurrence else {
        let mut headers = vec![];
        if let Some(t) = etag {
            headers.push(("If-Match", t));
        }
        let r = dav::request(&auth, "DELETE", href, &headers, None)?;
        return match r.status {
            200..=299 | 404 => Ok(()),
            412 => Err(tr!("The event was changed elsewhere in the meantime: reload the calendar and try again")),
            s => Err(tr!("Delete failed: the server answered {0}", s)),
        };
    };
    let local = local_tz();
    let (mut cals, server_etag) = fetch(&auth, href)?;
    let cal = cals.iter_mut().find(|c| c.name == "VCALENDAR").ok_or_else(|| tr!("Invalid event on the server"))?;
    // drop the modified version of that occurrence, if any
    cal.children.retain(|c| {
        c.name != "VEVENT" || c.prop("RECURRENCE-ID").and_then(ical::when).is_none_or(|w| occurrence_key(&w, &local) != occ)
    });
    let ev = master_mut(std::slice::from_mut(cal)).ok_or_else(|| tr!("Invalid event on the server"))?;
    let start = ical::when(ev.prop("DTSTART").ok_or_else(|| tr!("Event without a date"))?).ok_or_else(|| tr!("Event without a date"))?;
    let ts = Timestamp::from_millisecond(occ).map_err(|e| e.to_string())?;
    // EXDATE in the same form as DTSTART, as the standard requires
    let ex = match &start {
        When::Date(_) => ical::date_prop("EXDATE", ts.to_zoned_datetime(local.clone()).date()),
        When::Utc(_) => Prop::new("EXDATE", ical::fmt_utc(ts)),
        When::Floating(_) => Prop::new("EXDATE", ical::fmt_datetime(ts.to_zoned_datetime(local.clone()).datetime())),
        When::Zoned(_, id) => {
            let tz = ical::resolve_tz(id, &local);
            Prop::new("EXDATE", ical::fmt_datetime(ts.to_zoned_datetime(tz).datetime())).with_param("TZID", id)
        }
    };
    ev.props.push(ex);
    touch(ev);
    let tag = etag.map(str::to_string).or(server_etag).ok_or_else(|| tr!("The server does not provide the event's etag"))?;
    put(&auth, href, cal, ("If-Match", &tag))
}

/// After a change to the accounts: discovery must be done again.
pub fn forget(account_id: &str) {
    calendars_cache().lock().unwrap().remove(account_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res() -> Resource<'static> {
        Resource { account: "a", calendar: "c", href: "https://x/e.ics", etag: Some("\"1\"") }
    }

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn weekly_series_with_exdate_override_and_dst() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:s1\r\nSUMMARY:Meeting\r\n\
DTSTART;TZID=Europe/Rome:20261019T100000\r\nDTEND;TZID=Europe/Rome:20261019T110000\r\n\
RRULE:FREQ=WEEKLY;COUNT=4\r\nEXDATE;TZID=Europe/Rome:20261102T100000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID;TZID=Europe/Rome:20261026T100000\r\nSUMMARY:Moved\r\n\
DTSTART;TZID=Europe/Rome:20261027T150000\r\nDTEND;TZID=Europe/Rome:20261027T160000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = expand(ics, &res(), at("2026-10-01T00:00:00Z"), at("2026-12-01T00:00:00Z"), &local);
        let got: Vec<(String, String)> =
            v.iter().map(|e| (Timestamp::from_millisecond(e.start).unwrap().to_string(), e.title.clone())).collect();
        assert_eq!(
            got,
            [
                // summer time: 10:00 = 08:00Z; from 25 October standard time: 10:00 = 09:00Z
                ("2026-10-19T08:00:00Z".to_string(), "Meeting".to_string()),
                ("2026-10-27T14:00:00Z".to_string(), "Moved".to_string()),
                ("2026-11-09T09:00:00Z".to_string(), "Meeting".to_string()),
            ]
        );
        assert!(v.iter().all(|e| e.recurring));
    }

    #[test]
    fn all_day_yearly_from_google() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:h1\r\nSUMMARY:Christmas\r\nDTSTART;VALUE=DATE:20101225\r\n\
DTEND;VALUE=DATE:20101226\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = expand(ics, &res(), at("2026-12-01T00:00:00Z"), at("2027-01-01T00:00:00Z"), &local);
        assert_eq!(v.len(), 1);
        assert!(v[0].all_day);
        assert_eq!(Timestamp::from_millisecond(v[0].start).unwrap().to_string(), "2026-12-24T23:00:00Z");
        assert_eq!(v[0].end - v[0].start, 86_400_000);
    }

    #[test]
    fn meeting_details_are_read() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:m\r\nDTSTART:20261202T100000Z\r\nDURATION:PT1H\r\n\
URL:javascript:alert(1)\r\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\r\n\
ORGANIZER;CN=\"Rossi, Anna\":mailto:anna@example.com\r\n\
ATTENDEE;CN=Bruno;PARTSTAT=ACCEPTED:mailto:bruno@example.com\r\n\
ATTENDEE;PARTSTAT=NEEDS-ACTION:MAILTO:carla@example.com\r\n\
ATTENDEE;CUTYPE=ROOM;CN=Room 1:mailto:room@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = expand(ics, &res(), at("2026-12-01T00:00:00Z"), at("2026-12-03T00:00:00Z"), &local);
        let e = &v[0];
        assert_eq!(e.url, None);
        assert_eq!(e.conference.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(e.organizer.as_ref().unwrap().name.as_deref(), Some("Rossi, Anna"));
        let got: Vec<_> = e.attendees.iter().map(|p| (p.email.clone().unwrap(), p.status.clone().unwrap())).collect();
        assert_eq!(
            got,
            [("bruno@example.com".into(), "accepted".into()), ("carla@example.com".into(), "pending".into())]
        );
    }

    #[test]
    fn cancelled_and_out_of_range_are_skipped() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:x\r\nSTATUS:CANCELLED\r\nDTSTART:20261202T100000Z\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:y\r\nDTSTART:20260102T100000Z\r\nDURATION:PT1H\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(expand(ics, &res(), at("2026-12-01T00:00:00Z"), at("2027-01-01T00:00:00Z"), &local).is_empty());
    }

    #[test]
    fn draft_all_day_end_is_inclusive_in_ui() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let d = EventDraft {
            title: "Holidays".into(),
            location: String::new(),
            notes: String::new(),
            all_day: true,
            start: "2026-12-24".into(),
            end: "2026-12-26".into(),
            repeat: None,
        };
        let (s, e) = draft_times(&d, &local).unwrap();
        assert_eq!(when_prop("DTSTART", &s, &local).value, "20261224");
        assert_eq!(when_prop("DTEND", &e, &local).value, "20261227");
        let d = EventDraft { all_day: false, start: "2026-12-02T10:00".into(), end: "2026-12-02T11:30".into(), ..d };
        let (s, _) = draft_times(&d, &local).unwrap();
        let p = when_prop("DTSTART", &s, &local);
        assert_eq!((p.value.as_str(), p.param("TZID")), ("20261202T100000", Some("Europe/Rome")));
    }
}

/// Against the real servers of the configured accounts, read-only:
/// `cargo test --lib live_calendars -- --ignored --nocapture`
#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn live_calendars() {
        let l = super::list(true);
        for c in &l.calendars {
            println!("{} cal read_only={} color={}", c.account, c.read_only, c.color.is_some());
        }
        for e in &l.errors {
            println!("ERR {}: {}", e.account, e.message);
        }
        let now = jiff::Timestamp::now().as_millisecond();
        let day = 86_400_000;
        let t = std::time::Instant::now();
        let ev = super::events(now - 40 * day, now + 40 * day);
        println!("events in 80 days: {} ({} ms)", ev.events.len(), t.elapsed().as_millis());
        let rec = ev.events.iter().filter(|e| e.recurring).count();
        let all_day = ev.events.iter().filter(|e| e.all_day).count();
        println!("recurring: {rec}, all day: {all_day}");
        let conf = ev.events.iter().filter(|e| e.conference.is_some()).count();
        let url = ev.events.iter().filter(|e| e.url.is_some()).count();
        let org = ev.events.iter().filter(|e| e.organizer.is_some()).count();
        let att = ev.events.iter().filter(|e| !e.attendees.is_empty()).count();
        let html = ev.events.iter().filter(|e| e.notes.as_deref().is_some_and(|n| n.contains("<br") || n.contains("<a "))).count();
        println!("video call: {conf}, url: {url}, organizer: {org}, with attendees: {att}, html notes: {html}");
        for e in &ev.errors {
            println!("ERR {}: {}", e.account, e.message);
        }
        assert!(ev.events.iter().all(|e| e.end >= e.start));
        // edit and delete accept the real hrefs (checked without writing)
        let cfg = crate::config::load();
        let owned = ev.events.iter().filter(|e| cfg.account(&e.account).is_ok_and(|a| super::owned_calendar(a, &e.href).is_ok_and(|c| c.url == e.calendar))).count();
        println!("hrefs recognized: {owned}/{}", ev.events.len());
        assert_eq!(owned, ev.events.len());
        // to try the UI with real data: YATA_DUMP=<file.json>
        if let Ok(path) = std::env::var("YATA_DUMP") {
            let wide = super::events(now - 60 * day, now + 90 * day);
            let json = serde_json::json!({ "calendars": l.calendars, "events": wide.events });
            std::fs::write(path, json.to_string()).unwrap();
        }
    }
}
