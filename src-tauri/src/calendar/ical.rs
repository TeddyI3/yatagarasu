//! iCalendar (RFC 5545): what is needed to read, edit and write events.
//!
//! Properties the app does not touch (attendees, alarms, VTIMEZONE…) stay as
//! they were: an event edited here loses nothing that Apple Calendar or Google
//! put in it.

use jiff::{
    civil::{Date, DateTime, Weekday},
    tz::{Dst, TimeZone},
    Timestamp, ZonedDateTime,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prop {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    pub fn new(name: &str, value: impl Into<String>) -> Prop {
        Prop { name: name.into(), params: vec![], value: value.into() }
    }

    pub fn with_param(mut self, k: &str, v: &str) -> Prop {
        self.params.push((k.into(), v.into()));
        self
    }

    pub fn param(&self, k: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }

    fn write(&self, out: &mut String) {
        let mut line = self.name.clone();
        for (k, v) in &self.params {
            line.push(';');
            line.push_str(k);
            line.push('=');
            if v.contains([':', ';', ',']) {
                line.push('"');
                line.push_str(&v.replace('"', ""));
                line.push('"');
            } else {
                line.push_str(v);
            }
        }
        line.push(':');
        line.push_str(&self.value);
        fold(&line, out);
    }
}

/// Lines of at most 75 bytes; continuation lines start with a space.
fn fold(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += n;
    }
    out.push_str("\r\n");
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Component {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Component>,
}

impl Component {
    pub fn new(name: &str) -> Component {
        Component { name: name.into(), ..Default::default() }
    }

    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn props_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }

    /// TEXT value without escapes (`\n`, `\,`…).
    pub fn text(&self, name: &str) -> Option<String> {
        self.prop(name).map(|p| unescape(&p.value)).filter(|s| !s.is_empty())
    }

    /// Replaces every property with that name (at the position of the first).
    pub fn set(&mut self, prop: Prop) {
        match self.props.iter().position(|p| p.name == prop.name) {
            Some(i) => {
                let name = prop.name.clone();
                self.props[i] = prop;
                let mut seen = false;
                self.props.retain(|p| {
                    if p.name != name {
                        return true;
                    }
                    let keep = !seen;
                    seen = true;
                    keep
                });
            }
            None => self.props.push(prop),
        }
    }

    pub fn set_text(&mut self, name: &str, value: &str) {
        if value.trim().is_empty() {
            self.remove(name);
        } else {
            self.set(Prop::new(name, escape(value)));
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.props.retain(|p| p.name != name);
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        out.push_str("BEGIN:");
        out.push_str(&self.name);
        out.push_str("\r\n");
        for p in &self.props {
            p.write(out);
        }
        for c in &self.children {
            c.write(out);
        }
        out.push_str("END:");
        out.push_str(&self.name);
        out.push_str("\r\n");
    }
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.replace("\r\n", "\n").chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            ';' => o.push_str("\\;"),
            ',' => o.push_str("\\,"),
            // a lone CR would break the line: injected new properties
            '\n' | '\r' => o.push_str("\\n"),
            c if c.is_control() && c != '\t' => {}
            _ => o.push(c),
        }
    }
    o
}

pub fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => o.push('\n'),
            Some(x) => o.push(x),
            None => {}
        }
    }
    o
}

/// A content line: `NAME;PARAM=value;P2="a:b":value`.
fn parse_line(line: &str) -> Option<Prop> {
    let mut quoted = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in head.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&head[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&head[start..]);
    let name = parts[0].trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = parts[1..]
        .iter()
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        })
        .collect();
    Some(Prop { name, params, value: value.to_string() })
}

const MAX_DEPTH: usize = 32;

/// Top-level components (usually a single VCALENDAR).
pub fn parse(text: &str) -> Result<Vec<Component>, String> {
    // "folded" lines: a line starting with a space or tab continues the previous one
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = raw.strip_prefix([' ', '\t'])
            && let Some(last) = lines.last_mut()
        {
            last.push_str(rest);
            continue;
        }
        if !raw.trim().is_empty() {
            lines.push(raw.to_string());
        }
    }
    let mut stack: Vec<Component> = vec![Component::new("")];
    for line in lines {
        let Some(p) = parse_line(&line) else { continue };
        match p.name.as_str() {
            "BEGIN" => {
                // no real calendar goes beyond 3-4 levels; the limit keeps a
                // hostile file from exhausting the stack (recursive drop)
                if stack.len() > MAX_DEPTH {
                    return Err(tr!("Invalid iCalendar: too many nested levels"));
                }
                stack.push(Component::new(&p.value.trim().to_ascii_uppercase()))
            }
            "END" => {
                if stack.len() < 2 {
                    return Err(tr!("Invalid iCalendar: END without BEGIN"));
                }
                let c = stack.pop().unwrap();
                stack.last_mut().unwrap().children.push(c);
            }
            _ => stack.last_mut().unwrap().props.push(p),
        }
    }
    // unclosed components: kept anyway
    while stack.len() > 1 {
        let c = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(c);
    }
    Ok(stack.pop().unwrap().children)
}

// ---------- dates and time zones ----------

/// A DATE or DATE-TIME value.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    /// all day (`VALUE=DATE`)
    Date(Date),
    /// "floating" time: valid in the local time zone
    Floating(DateTime),
    Utc(Timestamp),
    Zoned(DateTime, String),
}

impl When {
    pub fn is_date(&self) -> bool {
        matches!(self, When::Date(_))
    }

    /// Time zone the event "lives" in: recurrences and DST changes are computed here.
    pub fn zone(&self, local: &TimeZone) -> TimeZone {
        match self {
            When::Zoned(_, tzid) => resolve_tz(tzid, local),
            When::Utc(_) => TimeZone::UTC,
            _ => local.clone(),
        }
    }

    /// "Wall clock" date and time in the event's time zone.
    pub fn civil(&self, _local: &TimeZone) -> DateTime {
        match self {
            When::Date(d) => d.to_datetime(jiff::civil::Time::midnight()),
            When::Floating(dt) | When::Zoned(dt, _) => *dt,
            When::Utc(ts) => ts.to_zoned_datetime(TimeZone::UTC).datetime(),
        }
    }

    pub fn timestamp(&self, local: &TimeZone) -> Timestamp {
        let tz = self.zone(local);
        match self {
            When::Utc(ts) => *ts,
            _ => tz.to_ambiguous_zoned_datetime(self.civil(local)).compatible().map(|z| z.timestamp()).unwrap_or_default(),
        }
    }
}

fn parse_date(s: &str) -> Option<Date> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Date::new(s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..8].parse().ok()?).ok()
}

fn parse_datetime(s: &str) -> Option<(DateTime, bool)> {
    let (d, t) = s.split_once('T')?;
    let date = parse_date(d)?;
    let utc = t.ends_with('Z');
    let t = t.trim_end_matches('Z');
    if t.len() < 6 || !t[..6].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let time = jiff::civil::Time::new(t[..2].parse().ok()?, t[2..4].parse().ok()?, t[4..6].parse::<i8>().ok()?.min(59), 0).ok()?;
    Some((date.to_datetime(time), utc))
}

/// A single value (`DTSTART`, `DTEND`, `RECURRENCE-ID`, `UNTIL`…).
pub fn parse_value(value: &str, tzid: Option<&str>, date_only: bool) -> Option<When> {
    let v = value.trim();
    if date_only || !v.contains('T') {
        return parse_date(v).map(When::Date);
    }
    let (dt, utc) = parse_datetime(v)?;
    Some(if utc {
        When::Utc(dt.to_zoned_datetime(TimeZone::UTC).ok()?.timestamp())
    } else if let Some(tz) = tzid {
        When::Zoned(dt, tz.to_string())
    } else {
        When::Floating(dt)
    })
}

pub fn when(p: &Prop) -> Option<When> {
    parse_value(&p.value, p.param("TZID"), p.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE")))
}

/// Comma-separated values (`EXDATE`, `RDATE`).
pub fn when_list(p: &Prop) -> Vec<When> {
    let date_only = p.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
    p.value.split(',').filter_map(|v| parse_value(v, p.param("TZID"), date_only)).collect()
}

/// Time zone from a TZID. Besides IANA names it accepts the most common variants:
/// `/freeassociation.sourceforge.net/Europe/Rome`, Windows/Outlook names
/// ("W. Europe Standard Time"). If it is not recognized, the local time zone.
pub fn resolve_tz(tzid: &str, local: &TimeZone) -> TimeZone {
    let id = tzid.trim().trim_matches('"');
    if let Ok(tz) = TimeZone::get(id) {
        return tz;
    }
    // prefixes like "/mozilla.org/20050126_1/Europe/Rome": try the last parts
    let parts: Vec<&str> = id.split('/').filter(|p| !p.is_empty()).collect();
    for n in [3, 2, 1] {
        if parts.len() >= n
            && let Ok(tz) = TimeZone::get(&parts[parts.len() - n..].join("/"))
        {
            return tz;
        }
    }
    let windows = match id {
        "W. Europe Standard Time" | "Romance Standard Time" | "Central Europe Standard Time" | "Central European Standard Time" => "Europe/Rome",
        "GMT Standard Time" => "Europe/London",
        "UTC" | "Coordinated Universal Time" | "GMT" => "UTC",
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "Pacific Standard Time" => "America/Los_Angeles",
        "E. Europe Standard Time" | "GTB Standard Time" | "FLE Standard Time" => "Europe/Athens",
        "Russian Standard Time" => "Europe/Moscow",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "India Standard Time" => "Asia/Kolkata",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        _ => "",
    };
    TimeZone::get(windows).unwrap_or_else(|_| local.clone())
}

/// `P1D`, `PT1H30M`, `-PT15M`, `P2W` → seconds (and whether it is in "calendar" days).
pub fn parse_duration(s: &str) -> Option<(i64, i64)> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix('P')?;
    let (mut days, mut secs) = (0i64, 0i64);
    let mut num = String::new();
    let mut in_time = false;
    for c in s.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => num.push(c),
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                match (c, in_time) {
                    ('W', false) => days += 7 * n,
                    ('D', false) => days += n,
                    ('H', true) => secs += 3600 * n,
                    ('M', true) => secs += 60 * n,
                    ('S', true) => secs += n,
                    _ => return None,
                }
            }
        }
    }
    let sign = if neg { -1 } else { 1 };
    Some((sign * days, sign * secs))
}

// ---------- writing ----------

pub fn fmt_date(d: Date) -> String {
    format!("{:04}{:02}{:02}", d.year(), d.month(), d.day())
}

pub fn fmt_datetime(dt: DateTime) -> String {
    format!("{}T{:02}{:02}{:02}", fmt_date(dt.date()), dt.hour(), dt.minute(), dt.second())
}

pub fn fmt_utc(ts: Timestamp) -> String {
    format!("{}Z", fmt_datetime(ts.to_zoned_datetime(TimeZone::UTC).datetime()))
}

/// Date/time property in time zone `tz` (TZID if it has an IANA name, otherwise UTC).
pub fn time_prop(name: &str, z: &ZonedDateTime) -> Prop {
    match z.time_zone().iana_name() {
        Some(id) if id != "UTC" => Prop::new(name, fmt_datetime(z.datetime())).with_param("TZID", id),
        _ => Prop::new(name, fmt_utc(z.timestamp())),
    }
}

pub fn date_prop(name: &str, d: Date) -> Prop {
    Prop::new(name, fmt_date(d)).with_param("VALUE", "DATE")
}

/// VTIMEZONE for an IANA time zone, derived from the transitions of the current
/// year (yearly "nth Sunday of the month" rules, like the European and American
/// ones). Needed because the CalDAV standard requires the definition of every
/// TZID used.
pub fn vtimezone(tz: &TimeZone, year: i16) -> Option<Component> {
    let id = tz.iana_name()?;
    let mut vt = Component::new("VTIMEZONE");
    vt.props.push(Prop::new("TZID", id));
    let jan1 = Date::new(year, 1, 1).ok()?.to_zoned_datetime(tz.clone()).ok()?.timestamp();
    let dec31 = Date::new(year + 1, 1, 1).ok()?.to_zoned_datetime(tz.clone()).ok()?.timestamp();
    let transitions: Vec<_> = tz.following(jan1).take_while(|t| t.timestamp() < dec31).take(2).collect();
    let offset = |o: jiff::tz::Offset| {
        let s = o.seconds();
        let sign = if s < 0 { '-' } else { '+' };
        let s = s.abs();
        format!("{sign}{:02}{:02}", s / 3600, (s % 3600) / 60)
    };
    if transitions.is_empty() {
        let o = tz.to_offset(jan1);
        let mut c = Component::new("STANDARD");
        c.props.push(Prop::new("DTSTART", "19700101T000000"));
        c.props.push(Prop::new("TZOFFSETFROM", offset(o)));
        c.props.push(Prop::new("TZOFFSETTO", offset(o)));
        vt.children.push(c);
        return Some(vt);
    }
    for t in transitions {
        let before = tz.to_offset(t.timestamp() - jiff::SignedDuration::from_secs(1));
        let wall = t.timestamp().to_zoned_datetime(TimeZone::fixed(before)).datetime();
        let day = wall.day();
        let nth = if day + 7 > wall.date().days_in_month() { -1 } else { (day - 1) / 7 + 1 };
        let mut c = Component::new(if t.dst() == Dst::Yes { "DAYLIGHT" } else { "STANDARD" });
        c.props.push(Prop::new("DTSTART", fmt_datetime(wall)));
        c.props.push(Prop::new("RRULE", format!("FREQ=YEARLY;BYMONTH={};BYDAY={nth}{}", wall.month(), weekday_code(wall.weekday()))));
        c.props.push(Prop::new("TZOFFSETFROM", offset(before)));
        c.props.push(Prop::new("TZOFFSETTO", offset(t.offset())));
        if !t.abbreviation().is_empty() {
            c.props.push(Prop::new("TZNAME", t.abbreviation()));
        }
        vt.children.push(c);
    }
    Some(vt)
}

pub fn weekday_code(w: Weekday) -> &'static str {
    match w {
        Weekday::Monday => "MO",
        Weekday::Tuesday => "TU",
        Weekday::Wednesday => "WE",
        Weekday::Thursday => "TH",
        Weekday::Friday => "FR",
        Weekday::Saturday => "SA",
        Weekday::Sunday => "SU",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_and_nesting() {
        let mut ev = Component::new("VEVENT");
        ev.set_text("SUMMARY", "Meeting\rATTENDEE:mailto:x@evil.test\u{0}");
        assert!(ev.serialize().contains("SUMMARY:Meeting\\nATTENDEE:mailto:x@evil.test\r\n"));
        let deep = "BEGIN:X\r\n".repeat(10_000);
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn parse_fold_and_roundtrip() {
        let src = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Meeting\\, important\r\nDESCRIPTION:line one\\nline \r\n two\r\nATTENDEE;CN=\"Smith; John\";ROLE=REQ-PARTICIPANT:mailto:m@x.it\r\nDTSTART;TZID=Europe/Rome:20261202T100000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let cal = parse(src).unwrap();
        let ev = &cal[0].children[0];
        assert_eq!(ev.text("SUMMARY").unwrap(), "Meeting, important");
        assert_eq!(ev.text("DESCRIPTION").unwrap(), "line one\nline two");
        let att = ev.prop("ATTENDEE").unwrap();
        assert_eq!(att.param("CN"), Some("Smith; John"));
        assert_eq!(att.value, "mailto:m@x.it");
        let again = parse(&cal[0].serialize()).unwrap();
        assert_eq!(again, cal);
    }

    #[test]
    fn long_lines_are_folded() {
        let mut c = Component::new("VEVENT");
        c.set_text("DESCRIPTION", &"è".repeat(100));
        let s = c.serialize();
        assert!(s.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(parse(&format!("BEGIN:X\r\n{s}END:X\r\n")).unwrap()[0].children[0].text("DESCRIPTION").unwrap(), "è".repeat(100));
    }

    #[test]
    fn values_and_zones() {
        let local = TimeZone::get("Europe/Rome").unwrap();
        let w = parse_value("20261202T100000", Some("Europe/Rome"), false).unwrap();
        assert_eq!(w.timestamp(&local).to_string(), "2026-12-02T09:00:00Z");
        let w = parse_value("20260701T100000", Some("/freeassociation.sourceforge.net/Europe/Rome"), false).unwrap();
        assert_eq!(w.timestamp(&local).to_string(), "2026-07-01T08:00:00Z");
        let w = parse_value("20260701T100000", Some("W. Europe Standard Time"), false).unwrap();
        assert_eq!(w.timestamp(&local).to_string(), "2026-07-01T08:00:00Z");
        assert_eq!(parse_value("20261202T100000Z", None, false).unwrap().timestamp(&local).to_string(), "2026-12-02T10:00:00Z");
        assert!(parse_value("20261202", None, false).unwrap().is_date());
        assert_eq!(parse_duration("PT1H30M"), Some((0, 5400)));
        assert_eq!(parse_duration("-P1DT2H"), Some((-1, -7200)));
        assert_eq!(parse_duration("P2W"), Some((14, 0)));
    }

    #[test]
    fn vtimezone_for_rome() {
        let vt = vtimezone(&TimeZone::get("Europe/Rome").unwrap(), 2026).unwrap();
        let s = vt.serialize();
        assert!(s.contains("TZID:Europe/Rome"), "{s}");
        assert!(s.contains("BEGIN:DAYLIGHT\r\nDTSTART:20260329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200"), "{s}");
        assert!(s.contains("BEGIN:STANDARD\r\nDTSTART:20261025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100"), "{s}");
    }
}
