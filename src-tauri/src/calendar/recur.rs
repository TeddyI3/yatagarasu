//! Recurrences (RRULE, RFC 5545 §3.3.10) computed in "wall clock" date/time
//! in the event's time zone: a meeting at 10 stays at 10 even after a daylight
//! saving change.
//!
//! Covers what Apple Calendar, Google and Outlook produce: daily, weekly,
//! monthly and yearly FREQ with INTERVAL, COUNT, UNTIL, BYDAY (including "2MO",
//! "-1FR"), BYMONTHDAY, BYMONTH, BYSETPOS and WKST. Hourly or minutely rules
//! (very rare in calendars) are not expanded.

use jiff::{
    civil::{Date, DateTime, Weekday},
    ToSpan,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: i32,
    pub count: Option<u32>,
    /// raw: to be interpreted in the event's time zone (see `occurrences`)
    pub until: Option<String>,
    /// (ordinal, day): ordinal 0 = every such day of the period
    pub by_day: Vec<(i32, Weekday)>,
    pub by_month_day: Vec<i32>,
    pub by_month: Vec<i8>,
    pub by_set_pos: Vec<i32>,
    pub week_start: Weekday,
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

pub fn parse(s: &str) -> Option<Rule> {
    let mut rule = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        by_day: vec![],
        by_month_day: vec![],
        by_month: vec![],
        by_set_pos: vec![],
        week_start: Weekday::Monday,
    };
    let mut freq = None;
    let nums = |v: &str| v.split(',').filter_map(|x| x.trim().parse().ok()).collect::<Vec<i32>>();
    for part in s.trim().split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match v.to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None, // HOURLY, MINUTELY…: not supported
                })
            }
            "INTERVAL" => rule.interval = v.parse::<i32>().ok()?.max(1),
            "COUNT" => rule.count = v.parse().ok(),
            "UNTIL" => rule.until = Some(v.to_string()),
            "BYDAY" => {
                for d in v.split(',') {
                    let d = d.trim().to_ascii_uppercase();
                    let (n, code) = d.split_at(d.len().saturating_sub(2));
                    let n = if n.is_empty() { 0 } else { n.trim_start_matches('+').parse().ok()? };
                    rule.by_day.push((n, weekday(code)?));
                }
            }
            "BYMONTHDAY" => rule.by_month_day = nums(v),
            "BYMONTH" => rule.by_month = nums(v).into_iter().filter(|m| (1..=12).contains(m)).map(|m| m as i8).collect(),
            "BYSETPOS" => rule.by_set_pos = nums(v),
            "WKST" => rule.week_start = weekday(&v.to_ascii_uppercase()).unwrap_or(Weekday::Monday),
            // BYHOUR/BYMINUTE/BYYEARDAY/BYWEEKNO: ignored (not used by common calendars)
            _ => {}
        }
    }
    rule.freq = freq?;
    Some(rule)
}

/// Start of the period (day, week, month or year) that contains `d`.
fn period_start(rule: &Rule, d: Date) -> Date {
    match rule.freq {
        Freq::Daily => d,
        Freq::Weekly => {
            let back = (d.weekday().to_monday_zero_offset() - rule.week_start.to_monday_zero_offset()).rem_euclid(7);
            d.checked_sub(i64::from(back).days()).unwrap_or(d)
        }
        Freq::Monthly => d.first_of_month(),
        Freq::Yearly => Date::new(d.year(), 1, 1).unwrap_or(d),
    }
}

fn next_period(rule: &Rule, p: Date) -> Option<Date> {
    let n = rule.interval;
    match rule.freq {
        Freq::Daily => p.checked_add(n.days()).ok(),
        Freq::Weekly => p.checked_add((7 * n).days()).ok(),
        Freq::Monthly => p.checked_add(n.months()).ok(),
        Freq::Yearly => p.checked_add(n.years()).ok(),
    }
}

/// Day `n` of the month (negative = from the end), if it exists.
fn month_day(first: Date, n: i32) -> Option<Date> {
    let len = i32::from(first.days_in_month());
    let day = if n > 0 { n } else { len + n + 1 };
    if day < 1 || day > len {
        return None;
    }
    first.with().day(day as i8).build().ok()
}

/// Days of `days` (a set of dates) that fall on weekday `wd`, chosen by
/// ordinal (`n` > 0 from the start, < 0 from the end, 0 = all).
fn pick_weekday(days: &[Date], n: i32, wd: Weekday) -> Vec<Date> {
    let all: Vec<Date> = days.iter().copied().filter(|d| d.weekday() == wd).collect();
    match n {
        0 => all,
        n if n > 0 => all.get(n as usize - 1).copied().into_iter().collect(),
        n => all.len().checked_sub(n.unsigned_abs() as usize).and_then(|i| all.get(i).copied()).into_iter().collect(),
    }
}

fn days_of_month(first: Date) -> Vec<Date> {
    (1..=first.days_in_month()).filter_map(|d| first.with().day(d).build().ok()).collect()
}

/// Candidate dates of a month (for MONTHLY, and YEARLY with BYMONTH).
fn month_dates(rule: &Rule, first: Date, start: Date) -> Vec<Date> {
    if !rule.by_month_day.is_empty() {
        let mut v: Vec<Date> = rule.by_month_day.iter().filter_map(|&n| month_day(first, n)).collect();
        if !rule.by_day.is_empty() {
            v.retain(|d| rule.by_day.iter().any(|(_, wd)| *wd == d.weekday()));
        }
        v
    } else if !rule.by_day.is_empty() {
        let days = days_of_month(first);
        rule.by_day.iter().flat_map(|&(n, wd)| pick_weekday(&days, n, wd)).collect()
    } else {
        month_day(first, i32::from(start.day())).into_iter().collect()
    }
}

fn period_dates(rule: &Rule, p: Date, start: Date) -> Vec<Date> {
    let mut v: Vec<Date> = match rule.freq {
        Freq::Daily => {
            let ok = (rule.by_day.is_empty() || rule.by_day.iter().any(|(_, wd)| *wd == p.weekday()))
                && (rule.by_month_day.is_empty() || rule.by_month_day.iter().any(|&n| month_day(p.first_of_month(), n) == Some(p)));
            if ok { vec![p] } else { vec![] }
        }
        Freq::Weekly => {
            let week: Vec<Date> = (0..7).filter_map(|i| p.checked_add(i.days()).ok()).collect();
            if rule.by_day.is_empty() {
                week.into_iter().filter(|d| d.weekday() == start.weekday()).collect()
            } else {
                week.into_iter().filter(|d| rule.by_day.iter().any(|(_, wd)| *wd == d.weekday())).collect()
            }
        }
        Freq::Monthly => month_dates(rule, p, start),
        Freq::Yearly => {
            if rule.by_month.is_empty() && rule.by_month_day.is_empty() && !rule.by_day.is_empty() {
                // "the 20th Monday of the year": ordinal over the whole year
                let days: Vec<Date> = (0..366).filter_map(|i| p.checked_add(i.days()).ok()).filter(|d| d.year() == p.year()).collect();
                rule.by_day.iter().flat_map(|&(n, wd)| pick_weekday(&days, n, wd)).collect()
            } else {
                let months: Vec<i8> = if rule.by_month.is_empty() { vec![start.month()] } else { rule.by_month.clone() };
                months
                    .into_iter()
                    .filter_map(|m| Date::new(p.year(), m, 1).ok())
                    .flat_map(|first| month_dates(rule, first, start))
                    .collect()
            }
        }
    };
    if !rule.by_month.is_empty() && rule.freq != Freq::Yearly {
        v.retain(|d| rule.by_month.contains(&d.month()));
    }
    v.sort();
    v.dedup();
    if !rule.by_set_pos.is_empty() {
        let len = v.len() as i32;
        let mut picked: Vec<Date> = rule
            .by_set_pos
            .iter()
            .filter_map(|&n| {
                let i = if n > 0 { n - 1 } else { len + n };
                (0..len).contains(&i).then(|| v[i as usize])
            })
            .collect();
        picked.sort();
        picked.dedup();
        v = picked;
    }
    v
}

/// First period on the grid of `p` (step INTERVAL) that does not go past `target`.
fn skip_to(rule: &Rule, p: Date, target: Date) -> Date {
    if target <= p {
        return p;
    }
    let n = i64::from(rule.interval);
    let steps = match rule.freq {
        Freq::Daily => (target - p).get_days() as i64 / n,
        Freq::Weekly => (target - p).get_days() as i64 / 7 / n,
        Freq::Monthly => {
            let months = (i64::from(target.year()) - i64::from(p.year())) * 12 + i64::from(target.month()) - i64::from(p.month());
            months / n
        }
        Freq::Yearly => (i64::from(target.year()) - i64::from(p.year())) / n,
    };
    if steps <= 0 {
        return p;
    }
    let moved = match rule.freq {
        Freq::Daily => p.checked_add((steps * n).days()),
        Freq::Weekly => p.checked_add((steps * n * 7).days()),
        Freq::Monthly => p.checked_add((steps * n).months()),
        Freq::Yearly => p.checked_add((steps * n).years()),
    };
    moved.ok().filter(|m| *m <= target).unwrap_or(p)
}

/// Occurrences between `from` and `range_end` inclusive, counting from `start`
/// (always the first, as the standard requires) for COUNT; `until` is already in
/// the event's time zone.
pub fn occurrences(rule: &Rule, start: DateTime, until: Option<DateTime>, from: DateTime, range_end: DateTime) -> Vec<DateTime> {
    // safety limit: a daily rule over 50 years is ~18,000 periods
    const MAX_PERIODS: usize = 40_000;
    if start > range_end {
        return vec![];
    }
    let mut out = if start >= from { vec![start] } else { vec![] };
    let mut produced = 1u32;
    if rule.count == Some(1) {
        return out;
    }
    let time = start.time();
    let mut p = period_start(rule, start.date());
    // without COUNT there is no need to count past occurrences: jump to the
    // periods of the range (series started decades ago stay cheap and complete)
    if rule.count.is_none() {
        p = skip_to(rule, p, period_start(rule, from.date()));
    }
    for _ in 0..MAX_PERIODS {
        for d in period_dates(rule, p, start.date()) {
            let dt = d.to_datetime(time);
            if dt <= start {
                continue;
            }
            if until.is_some_and(|u| dt > u) || rule.count.is_some_and(|c| produced >= c) || dt > range_end {
                return out;
            }
            produced += 1;
            if dt >= from {
                out.push(dt);
            }
        }
        match next_period(rule, p) {
            Some(n) if n.to_datetime(jiff::civil::Time::midnight()) <= range_end => p = n,
            _ => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn old_series_are_skipped_not_lost() {
        // daily since 1900 (past the period limit) and every 3 months since 1950
        let daily = parse("FREQ=DAILY;BYDAY=MO").unwrap();
        let start = date(1900, 1, 1).at(9, 0, 0, 0);
        let got = occurrences(&daily, start, None, date(2026, 12, 1).at(0, 0, 0, 0), date(2026, 12, 15).at(0, 0, 0, 0));
        assert_eq!(got, [date(2026, 12, 7).at(9, 0, 0, 0), date(2026, 12, 14).at(9, 0, 0, 0)]);
        let quarterly = parse("FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=15").unwrap();
        let got = occurrences(&quarterly, date(1950, 1, 15).at(8, 0, 0, 0), None, date(2026, 11, 1).at(0, 0, 0, 0), date(2027, 3, 1).at(0, 0, 0, 0));
        assert_eq!(got, [date(2027, 1, 15).at(8, 0, 0, 0)]);
        let weekly = parse("FREQ=WEEKLY;INTERVAL=2;BYDAY=WE").unwrap();
        let got = occurrences(&weekly, date(2001, 1, 3).at(10, 0, 0, 0), None, date(2026, 12, 1).at(0, 0, 0, 0), date(2026, 12, 31).at(0, 0, 0, 0));
        // 2001-01-03 + multiples of 14 days
        assert!(got.iter().all(|d| (d.date() - date(2001, 1, 3)).get_days() % 14 == 0 && d.date().weekday() == Weekday::Wednesday));
        assert_eq!(got.len(), 3); // 2, 16 and 30 December
    }

    fn run(r: &str, start: DateTime, end: DateTime) -> Vec<String> {
        occurrences(&parse(r).unwrap(), start, None, start, end).iter().map(|d| d.to_string()).collect()
    }

    #[test]
    fn weekly_by_day_with_count() {
        let v = run("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4", date(2026, 12, 2).at(10, 0, 0, 0), date(2027, 6, 1).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-12-02T10:00:00", "2026-12-07T10:00:00", "2026-12-09T10:00:00", "2026-12-14T10:00:00"]);
    }

    #[test]
    fn monthly_last_friday_and_second_monday() {
        let v = run("FREQ=MONTHLY;BYDAY=-1FR", date(2026, 1, 30).at(9, 0, 0, 0), date(2026, 4, 30).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-01-30T09:00:00", "2026-02-27T09:00:00", "2026-03-27T09:00:00", "2026-04-24T09:00:00"]);
        let v = run("FREQ=MONTHLY;BYDAY=2MO;INTERVAL=2", date(2026, 1, 12).at(9, 0, 0, 0), date(2026, 6, 1).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-01-12T09:00:00", "2026-03-09T09:00:00", "2026-05-11T09:00:00"]);
    }

    #[test]
    fn monthly_31st_skips_short_months() {
        let v = run("FREQ=MONTHLY", date(2026, 1, 31).at(8, 0, 0, 0), date(2026, 6, 1).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-01-31T08:00:00", "2026-03-31T08:00:00", "2026-05-31T08:00:00"]);
    }

    #[test]
    fn yearly_birthday_and_until() {
        let rule = parse("FREQ=YEARLY;UNTIL=20280101").unwrap();
        let s = date(2024, 2, 29).at(0, 0, 0, 0);
        let v = occurrences(&rule, s, Some(date(2028, 3, 1).at(0, 0, 0, 0)), s, date(2040, 1, 1).at(0, 0, 0, 0));
        assert_eq!(v.iter().map(|d| d.to_string()).collect::<Vec<_>>(), ["2024-02-29T00:00:00", "2028-02-29T00:00:00"]);
        let v = run("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", date(2026, 11, 26).at(0, 0, 0, 0), date(2028, 1, 1).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-11-26T00:00:00", "2027-11-25T00:00:00"]);
    }

    #[test]
    fn last_weekday_of_month_with_setpos() {
        let v = run("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", date(2026, 1, 30).at(17, 0, 0, 0), date(2026, 3, 31).at(23, 0, 0, 0));
        assert_eq!(v, ["2026-01-30T17:00:00", "2026-02-27T17:00:00", "2026-03-31T17:00:00"]);
    }

    #[test]
    fn daily_interval_stops_at_range() {
        let v = run("FREQ=DAILY;INTERVAL=3", date(2026, 12, 1).at(7, 30, 0, 0), date(2026, 12, 10).at(0, 0, 0, 0));
        assert_eq!(v, ["2026-12-01T07:30:00", "2026-12-04T07:30:00", "2026-12-07T07:30:00"]);
        assert!(parse("FREQ=HOURLY").is_none());
        // COUNT counts from the start even if the requested range begins later
        let rule = parse("FREQ=DAILY;COUNT=5").unwrap();
        let s = date(2026, 12, 1).at(9, 0, 0, 0);
        let v = occurrences(&rule, s, None, date(2026, 12, 4).at(0, 0, 0, 0), date(2027, 1, 1).at(0, 0, 0, 0));
        assert_eq!(v.iter().map(|d| d.to_string()).collect::<Vec<_>>(), ["2026-12-04T09:00:00", "2026-12-05T09:00:00"]);
    }
}
