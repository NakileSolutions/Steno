//! Lecture d'iCalendar (RFC 5545) : événements, participants, fuseaux, récurrences.
//!
//! Volontairement limité à ce dont Sténo a besoin : `VEVENT` avec `DTSTART`/`DTEND`/`DURATION`,
//! `RRULE` (FREQ DAILY/WEEKLY/MONTHLY/YEARLY, INTERVAL, COUNT, UNTIL, BYDAY, BYMONTHDAY),
//! `EXDATE`, `RECURRENCE-ID` (occurrence modifiée ou annulée), participants et organisateur.
//!
//! `RRULE` also reads BYMONTH, BYSETPOS and WKST. A rule with any other part (BYWEEKNO,
//! BYYEARDAY, BYHOUR, BYMINUTE, BYSECOND, an extension) lists only its first occurrence, with a
//! warning in the log: a series Sténo cannot expand is never turned into extra meetings. A
//! malformed value makes the whole rule unreadable, with the same result.
//!
//! A calendar comes from outside (an invitation, a subscribed address) and is expanded next to
//! the recording, so the work is bounded: [`MAX_LIST_VALUES`] values per rule list, a step budget
//! per series and per source ([`Budget`]), and [`MAX_OCCURRENCES`] occurrences kept per source.

use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::tz::{TimeZone, TimeZoneDatabase};
use jiff::{SignedDuration, Span, ZonedDateTime};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Prop {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    pub(crate) fn param(&self, k: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
}

/// Lignes dépliées (une ligne commençant par un espace ou une tabulation continue la précédente).
pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let continued = line.starts_with(' ') || line.starts_with('\t');
        if let Some(last) = out.last_mut().filter(|_| continued) {
            last.push_str(&line[1..]);
        } else if !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

pub(crate) fn parse_prop(line: &str) -> Option<Prop> {
    // Le ':' qui sépare la valeur est le premier hors guillemets.
    let mut in_quotes = false;
    let mut split = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                split = Some(i);
                break;
            }
            _ => {}
        }
    }
    let split = split?;
    let (head, value) = (&line[..split], &line[split + 1..]);
    let mut parts = vec![];
    let mut cur = String::new();
    in_quotes = false;
    for c in head.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    parts.push(cur);
    let name = parts.remove(0).to_ascii_uppercase();
    let params = parts.into_iter().filter_map(|p| p.split_once('=').map(|(k, v)| (k.to_ascii_uppercase(), v.to_string()))).collect();
    Some(Prop { name, params, value: value.to_string() })
}

/// Texte iCalendar : `\n`, `\,`, `\;`, `\\`.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Composants `VEVENT` (propriétés à plat ; les `VALARM` imbriquées sont ignorées).
///
/// Unbalanced nesting (a `BEGIN:VALARM` without its `END:VALARM`, or a stray `END:`) only
/// affects the event that contains it: the depth is reset at each `BEGIN:VEVENT`.
pub(crate) fn vevents(text: &str) -> Vec<Vec<Prop>> {
    let mut out = vec![];
    let mut cur: Option<Vec<Prop>> = None;
    let mut depth_skip: usize = 0;
    let mut unbalanced = false;
    for line in unfold(text) {
        let up = line.to_ascii_uppercase();
        if up == "BEGIN:VEVENT" {
            cur = Some(vec![]);
            depth_skip = 0;
            unbalanced = false;
            continue;
        }
        if up == "END:VEVENT" {
            if let Some(c) = cur.take() {
                if unbalanced || depth_skip > 0 {
                    let uid = c.iter().find(|p| p.name == "UID").map_or("?", |p| p.value.as_str());
                    crate::log::debug(&format!("calendar: unbalanced nested components in event {uid}"));
                }
                out.push(c);
            }
            continue;
        }
        if cur.is_some() && up.starts_with("BEGIN:") {
            depth_skip += 1;
            continue;
        }
        if cur.is_some() && up.starts_with("END:") {
            unbalanced |= depth_skip == 0;
            depth_skip = depth_skip.saturating_sub(1);
            continue;
        }
        if depth_skip == 0
            && let (Some(c), Some(p)) = (cur.as_mut(), parse_prop(&line))
        {
            c.push(p);
        }
    }
    out
}

// MARK: - Dates

/// Fuseaux Windows (Outlook / Exchange) courants → IANA.
fn windows_zone(name: &str) -> Option<&'static str> {
    Some(match name {
        "Romance Standard Time" => "Europe/Paris",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Central European Standard Time" => "Europe/Warsaw",
        "GMT Standard Time" => "Europe/London",
        "Greenwich Standard Time" => "Atlantic/Reykjavik",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "FLE Standard Time" => "Europe/Kiev",
        "GTB Standard Time" => "Europe/Bucharest",
        "Russian Standard Time" => "Europe/Moscow",
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Atlantic Standard Time" => "America/Halifax",
        "Canada Central Standard Time" => "America/Regina",
        "Morocco Standard Time" => "Africa/Casablanca",
        "W. Central Africa Standard Time" => "Africa/Lagos",
        "South Africa Standard Time" => "Africa/Johannesburg",
        "India Standard Time" => "Asia/Kolkata",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "Singapore Standard Time" => "Asia/Singapore",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "UTC" | "Coordinated Universal Time" => "UTC",
        _ => return None,
    })
}

/// An IANA zone or alias: from the system database first (kept up to date by the distribution),
/// then from the copy bundled into the binary, which also knows the legacy aliases
/// (`Europe/Kiev`) that some distributions ship in a separate package.
fn lookup_tz(name: &str) -> Option<TimeZone> {
    if name.is_empty() {
        return None;
    }
    TimeZone::get(name).or_else(|_| TimeZoneDatabase::bundled().get(name)).ok()
}

fn resolve_tz(tzid: &str) -> Option<TimeZone> {
    let t = tzid.trim().trim_matches('"');
    // Certains clients préfixent l'identifiant (« /freeassociation.sourceforge.net/Europe/Paris »).
    let candidates = [t, t.rsplit_once("/Tzfile/").map(|x| x.1).unwrap_or(t), windows_zone(t).unwrap_or("")];
    for c in candidates {
        if let Some(z) = lookup_tz(c) {
            return Some(z);
        }
        // Dernières composantes « Zone/Ville ».
        let parts: Vec<&str> = c.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2
            && let Some(z) = lookup_tz(&format!("{}/{}", parts[parts.len() - 2], parts[parts.len() - 1]))
        {
            return Some(z);
        }
    }
    None
}

/// Instant d'une date iCalendar, fuseau compris. Le second élément vaut `true` pour une date seule (journée entière).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Zone {
    Utc,
    Floating,
    Tz(TimeZone),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IcalTime {
    pub naive: DateTime,
    pub zone: Zone,
    pub date_only: bool,
}

impl IcalTime {
    pub(crate) fn to_local(&self) -> Option<ZonedDateTime> {
        localize(self.naive, &self.zone)
    }
}

/// `naive` read in `zone`, as a time in the system time zone. A local time that a daylight
/// saving change skips or repeats resolves as RFC 5545 (§3.3.5) says: in a gap, with the offset
/// from before the gap (02:30 in a 02:00 → 03:00 gap is 03:30); in a fold, to the first of the
/// two times.
fn localize(naive: DateTime, zone: &Zone) -> Option<ZonedDateTime> {
    let system = TimeZone::system();
    match zone {
        Zone::Utc => TimeZone::UTC.to_zoned_datetime(naive).ok().map(|t| t.with_time_zone(system)),
        Zone::Floating => system.to_ambiguous_zoned_datetime(naive).compatible().ok(),
        Zone::Tz(z) => z.to_ambiguous_zoned_datetime(naive).compatible().ok().map(|t| t.with_time_zone(system)),
    }
}

/// A fixed-width run of ASCII digits (`None` for a sign, a space or a missing slice).
fn number<T: std::str::FromStr>(s: Option<&str>) -> Option<T> {
    s.filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// `YYYYMMDD`.
fn parse_date(s: &str) -> Option<Date> {
    if s.len() != 8 {
        return None;
    }
    Date::new(number(s.get(0..4))?, number(s.get(4..6))?, number(s.get(6..8))?).ok()
}

pub(crate) fn parse_time(value: &str, tzid: Option<&str>) -> Option<IcalTime> {
    let v = value.trim();
    if v.len() == 8 {
        let d = parse_date(v)?;
        return Some(IcalTime { naive: d.to_datetime(Time::midnight()), zone: Zone::Floating, date_only: true });
    }
    let (body, utc) = match v.strip_suffix('Z') {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (date, time) = body.split_once('T')?;
    if time.len() != 6 {
        return None;
    }
    let time = Time::new(number(time.get(0..2))?, number(time.get(2..4))?, number(time.get(4..6))?, 0).ok()?;
    let naive = parse_date(date)?.to_datetime(time);
    let zone = if utc { Zone::Utc } else { tzid.and_then(resolve_tz).map(Zone::Tz).unwrap_or(Zone::Floating) };
    Some(IcalTime { naive, zone, date_only: false })
}

fn prop_time(p: &Prop) -> Option<IcalTime> {
    parse_time(&p.value, p.param("TZID"))
}

/// Longest accepted duration, in seconds (about 292 million years, far past the last calendar
/// date): a longer one is refused, as it always was, instead of overflowing later.
const MAX_DURATION_S: i64 = i64::MAX / 1_000;

/// `PT1H30M`, `P1D`, `-PT15M`…
pub(crate) fn parse_duration(s: &str) -> Option<SignedDuration> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix('P')?;
    let mut total = 0i64;
    let mut num = String::new();
    let mut in_time = false;
    for c in s.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => num.push(c),
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                let unit = match (c, in_time) {
                    ('W', _) => 7 * 86_400,
                    ('D', _) => 86_400,
                    ('H', true) => 3_600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
                total = total.checked_add(n.checked_mul(unit)?)?;
            }
        }
    }
    (total <= MAX_DURATION_S).then(|| SignedDuration::from_secs(if neg { -total } else { total }))
}

// MARK: - Récurrence

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RRule {
    pub freq: String,
    pub interval: i64,
    pub count: Option<usize>,
    pub until: Option<IcalTime>,
    /// (rang facultatif, jour) : `MO`, `1MO`, `-1FR`.
    pub by_day: Vec<(Option<i32>, Weekday)>,
    pub by_month_day: Vec<i32>,
    /// Months (1 to 12) the rule is limited to.
    pub by_month: Vec<i8>,
    /// Positions (1-based, negative from the end) kept among the candidates of each period.
    pub by_set_pos: Vec<i32>,
    /// First day of the week (`WKST`), Monday when absent.
    pub week_start: Option<Weekday>,
    /// First rule part Sténo does not expand (`BYHOUR`, `BYWEEKNO`…): only the first occurrence
    /// is listed, rather than a series that may hold days the calendar does not.
    pub unsupported: Option<String>,
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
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

/// Most values read from one list of a rule (`BYDAY`, `BYMONTHDAY`, `BYMONTH`, `BYSETPOS`),
/// repeats included: a longer one makes the rule unreadable.
const MAX_LIST_VALUES: usize = 366;

/// The values of a comma-separated rule list, each kept once, in their order. `read` returns
/// `None` to make the whole rule unreadable, `Some(None)` to leave a value out.
fn rule_list<T: PartialEq>(value: &str, read: impl Fn(&str) -> Option<Option<T>>) -> Option<Vec<T>> {
    let mut out = vec![];
    for (i, item) in value.split(',').enumerate() {
        if i >= MAX_LIST_VALUES {
            return None;
        }
        if let Some(v) = read(item.trim())?
            && !out.contains(&v)
        {
            out.push(v);
        }
    }
    Some(out)
}

pub(crate) fn parse_rrule(s: &str) -> Option<RRule> {
    let mut r = RRule { interval: 1, ..Default::default() };
    // Some generators end the rule with a `;`: an empty part is not an error.
    for part in s.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=')?;
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => r.freq = v.to_ascii_uppercase(),
            "INTERVAL" => r.interval = v.parse().ok().filter(|n: &i64| *n > 0).unwrap_or(1),
            "COUNT" => r.count = v.parse().ok(),
            "UNTIL" => r.until = parse_time(v, None),
            "BYDAY" => {
                r.by_day = rule_list(v, |d| {
                    let d = d.to_ascii_uppercase();
                    if !d.is_ascii() || d.len() < 2 {
                        return None;
                    }
                    let (rank, day) = d.split_at(d.len() - 2);
                    let rank = if rank.is_empty() { None } else { Some(rank.parse().ok()?) };
                    Some(Some((rank, weekday(day)?)))
                })?;
            }
            "BYMONTHDAY" => r.by_month_day = rule_list(v, |x| Some(x.parse().ok()))?,
            "BYMONTH" => r.by_month = rule_list(v, |m| m.parse().ok().filter(|m| (1..=12).contains(m)).map(Some))?,
            "BYSETPOS" => {
                r.by_set_pos = rule_list(v, |p| p.parse().ok().filter(|p: &i32| *p != 0 && p.unsigned_abs() <= 366).map(Some))?;
            }
            "WKST" => r.week_start = Some(weekday(&v.trim().to_ascii_uppercase())?),
            other => {
                r.unsupported.get_or_insert_with(|| other.to_string());
            }
        }
    }
    (!r.freq.is_empty()).then_some(r)
}

/// RFC 5545 `BYSETPOS`: the candidates of one period (sorted) at `positions`, 1-based, negative
/// counting from the end. All of them without `BYSETPOS`.
fn set_positions(candidates: Vec<Date>, positions: &[i32]) -> Vec<Date> {
    if positions.is_empty() {
        return candidates;
    }
    let mut out: Vec<Date> = positions
        .iter()
        .filter_map(|&p| {
            let index = if p > 0 { usize::try_from(p - 1).ok() } else { candidates.len().checked_sub(p.unsigned_abs() as usize) };
            index.and_then(|i| candidates.get(i).copied())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Day `day` of the month of `first`, `None` when the month has no such day.
fn day_of(first: Date, day: i8) -> Option<Date> {
    Date::new(first.year(), first.month(), day).ok()
}

/// `d` moved by `n` days, `None` past the representable dates.
fn add_days(d: Date, n: i64) -> Option<Date> {
    d.checked_add(Span::new().try_days(n).ok()?).ok()
}

/// `BYMONTHDAY` value `md` in the month of `first`. RFC 5545: -1 is the last day of the month;
/// days outside the month (0, -31 in February, 31 in April) are `None`.
fn month_day(first: Date, md: i32) -> Option<Date> {
    let n = first.days_in_month();
    let day = if md > 0 {
        i8::try_from(md).ok()
    } else {
        i32::from(n).checked_add(md).and_then(|d| d.checked_add(1)).and_then(|d| i8::try_from(d).ok())
    };
    day.filter(|d| (1..=n).contains(d)).and_then(|d| day_of(first, d))
}

/// Jours d'un mois correspondant à BYDAY (avec rang) et BYMONTHDAY.
fn month_days(first: Date, rule: &RRule, default_day: i8) -> Vec<Date> {
    let mut weekdays: Vec<Date> = vec![];
    // The days of the month by weekday (Monday first), listed once whatever the length of BYDAY.
    let mut by_weekday: [Vec<Date>; 7] = Default::default();
    if !rule.by_day.is_empty() {
        for d in (1..=first.days_in_month()).filter_map(|d| day_of(first, d)) {
            if let Some(same) = by_weekday.get_mut(usize::from(d.weekday().to_monday_zero_offset().unsigned_abs())) {
                same.push(d);
            }
        }
    }
    for &(rank, wd) in &rule.by_day {
        let Some(all) = by_weekday.get(usize::from(wd.to_monday_zero_offset().unsigned_abs())) else { continue };
        match rank {
            None => weekdays.extend(all),
            Some(r) if r > 0 => weekdays.extend(all.get(r.unsigned_abs() as usize - 1)),
            Some(r) if r < 0 => weekdays.extend(all.len().checked_sub(r.unsigned_abs() as usize).and_then(|i| all.get(i))),
            _ => {}
        }
    }
    weekdays.sort();
    weekdays.dedup();
    let mut days: Vec<Date> = if !rule.by_month_day.is_empty() {
        let month_days = rule.by_month_day.iter().filter_map(|&md| month_day(first, md));
        // With both, a day must match both (Friday the 13th: BYDAY=FR;BYMONTHDAY=13).
        month_days.filter(|d| rule.by_day.is_empty() || weekdays.binary_search(d).is_ok()).collect()
    } else if !rule.by_day.is_empty() {
        weekdays
    } else {
        day_of(first, default_day).into_iter().collect()
    };
    days.sort();
    days.dedup();
    days
}

/// `UNTIL` as a wall-clock time in `zone`, the event's zone, where the expansion compares it.
/// RFC 5545 (§3.3.10) writes it in UTC when `DTSTART` has a `TZID`: that is an instant, read in
/// the event's zone (08:30 UTC is 09:30 in Paris). A floating or date-only `UNTIL` is already a
/// wall-clock time.
fn until_wall_clock(until: &IcalTime, zone: &TimeZone) -> DateTime {
    if until.zone != Zone::Utc {
        return until.naive;
    }
    TimeZone::UTC.to_zoned_datetime(until.naive).map(|t| t.with_time_zone(zone.clone()).datetime()).unwrap_or(until.naive)
}

/// Steps one series may take to expand: one per period (day, week, month or year), plus one per
/// value of the rule's lists read in it. A daily series that has counted its occurrences
/// (`COUNT`) for 270 years fits.
const SERIES_BUDGET: usize = 100_000;
/// Steps all the series of one calendar source may take together: under a second or so of work,
/// far more than years of a busy calendar need.
const SOURCE_BUDGET: usize = 5_000_000;

/// The steps left to expand recurrences.
pub(crate) struct Budget {
    left: usize,
    /// A step was refused: the expansion is incomplete.
    spent: bool,
}

impl Budget {
    fn new(left: usize) -> Self {
        Budget { left, spent: false }
    }

    /// Takes `steps`; `false` once there are not enough left.
    fn take(&mut self, steps: usize) -> bool {
        match self.left.checked_sub(steps) {
            Some(left) => self.left = left,
            None => {
                self.left = 0;
                self.spent = true;
            }
        }
        !self.spent
    }
}

/// Every occurrence from `start` ([`occurrences_between`] without a window start).
#[cfg(test)]
pub(crate) fn occurrences(start: DateTime, rule: &RRule, horizon: DateTime, max: usize) -> Vec<DateTime> {
    occurrences_between(start, rule, start, horizon, max, &mut Budget::new(SERIES_BUDGET))
}

/// Débuts des occurrences (heure locale du fuseau de l'événement), dans l'ordre, jusqu'à `until_naive`.
/// `rule.until` is compared as a wall-clock time in that zone: `expand` converts a UTC one first.
/// Expansion stops at the first step that would leave the range of `Date`, or once `budget` is
/// spent: the occurrences found until then are returned.
///
/// Only the occurrences that start at or after `from` are returned, at most `max` of them.
/// Earlier ones are not stored and do not count against `max`, but still count for `COUNT`:
/// a series that started long ago is listed however many occurrences it had before `from`.
/// Without `COUNT`, daily and weekly rules jump straight to the period before `from`.
pub(crate) fn occurrences_between(
    start: DateTime,
    rule: &RRule,
    from: DateTime,
    horizon: DateTime,
    max: usize,
    budget: &mut Budget,
) -> Vec<DateTime> {
    let time = start.time();
    let date = start.date();
    let until = rule.until.as_ref().map(|u| u.naive);
    let mut out = vec![];
    let mut emitted = 0usize;
    let mut push = |d: Date, out: &mut Vec<DateTime>| -> bool {
        let t = d.to_datetime(time);
        if t < start {
            return true;
        }
        if until.map(|u| t > u).unwrap_or(false) || t > horizon || rule.count.map(|c| emitted >= c).unwrap_or(false) {
            return false;
        }
        emitted += 1;
        if t < from {
            return true;
        }
        if out.len() >= max {
            return false;
        }
        out.push(t);
        true
    };
    // Whole periods of `period_days` days to skip from `first` so as to land just before `from`
    // (one period early, for the days of a week that come before its first day). Only without
    // COUNT, which needs every earlier occurrence counted.
    let skip = |first: Date, period_days: i64| -> i64 {
        if rule.count.is_some() || period_days <= 0 {
            return 0;
        }
        let days = first.until(from.date()).map(|s| i64::from(s.get_days())).unwrap_or(0);
        (days / period_days - 1).max(0)
    };
    if rule.unsupported.is_some() {
        push(date, &mut out);
        return out;
    }
    let after_horizon = |hours: i64| horizon.checked_add(SignedDuration::from_hours(hours)).unwrap_or(DateTime::MAX);
    let in_months = |d: Date| rule.by_month.is_empty() || rule.by_month.contains(&d.month());
    // What one period of the rule costs; `months` is how many months it goes through.
    let period_cost = |months: usize| months * (1 + rule.by_day.len() + rule.by_month_day.len()) + rule.by_set_pos.len();
    match rule.freq.as_str() {
        "DAILY" => {
            let step = Span::new().try_days(rule.interval).ok();
            let periods = skip(date, rule.interval);
            let Some(mut d) = periods.checked_mul(rule.interval).and_then(|n| add_days(date, n)) else { return out };
            loop {
                // Checked before BYDAY, so a rule whose days never match still ends at the horizon.
                let t = d.to_datetime(time);
                if t > horizon || until.is_some_and(|u| t > u) || !budget.take(period_cost(1)) {
                    break;
                }
                let ok_day = (rule.by_day.is_empty() || rule.by_day.iter().any(|(_, w)| *w == d.weekday()))
                    && in_months(d)
                    && (rule.by_month_day.is_empty() || rule.by_month_day.iter().any(|&md| month_day(d.first_of_month(), md) == Some(d)));
                // Each period is one day: BYSETPOS keeps it at position 1 or -1.
                let ok_day = ok_day && !set_positions(vec![d], &rule.by_set_pos).is_empty();
                if ok_day && !push(d, &mut out) {
                    break;
                }
                match step.and_then(|s| d.checked_add(s).ok()) {
                    Some(next) => d = next,
                    None => break,
                }
            }
        }
        "WEEKLY" => {
            let days: Vec<Weekday> =
                if rule.by_day.is_empty() { vec![date.weekday()] } else { rule.by_day.iter().map(|(_, w)| *w).collect() };
            let (step, limit) = (Span::new().try_weeks(rule.interval).ok(), after_horizon(7 * 24));
            // Weeks start on WKST, Monday by default: with INTERVAL > 1 it decides which weeks a
            // day before or after it belongs to.
            let week_start = rule.week_start.unwrap_or(Weekday::Monday);
            let offset = |w: Weekday| i64::from(w.since(week_start));
            let Some(first_week) = add_days(date, -offset(date.weekday())) else { return out };
            let period_days = rule.interval.checked_mul(7).unwrap_or(0);
            let Some(mut week) = skip(first_week, period_days).checked_mul(period_days).and_then(|n| add_days(first_week, n)) else {
                return out;
            };
            'outer: while budget.take(period_cost(1)) {
                let mut in_week: Vec<Date> = days.iter().filter_map(|w| add_days(week, offset(*w))).filter(|d| in_months(*d)).collect();
                in_week.sort();
                in_week.dedup();
                for d in set_positions(in_week, &rule.by_set_pos) {
                    if !push(d, &mut out) {
                        break 'outer;
                    }
                }
                match step.and_then(|s| week.checked_add(s).ok()) {
                    Some(next) if next.to_datetime(time) <= limit => week = next,
                    _ => break,
                }
            }
        }
        "MONTHLY" => {
            let step = Span::new().try_months(rule.interval).ok();
            let limit = after_horizon(31 * 24);
            let mut first = date.first_of_month();
            'months: for _ in 0..2_400 {
                if !budget.take(period_cost(1)) {
                    break;
                }
                let candidates = if in_months(first) { month_days(first, rule, date.day()) } else { vec![] };
                for d in set_positions(candidates, &rule.by_set_pos) {
                    if !push(d, &mut out) {
                        break 'months;
                    }
                }
                match step.and_then(|s| first.checked_add(s).ok()) {
                    Some(f) if f.to_datetime(time) <= limit => first = f,
                    _ => break,
                }
            }
        }
        "YEARLY" => {
            // The months of BYMONTH, else DTSTART's; BYSETPOS picks among the days of the year.
            let mut months = if rule.by_month.is_empty() { vec![date.month()] } else { rule.by_month.clone() };
            months.sort();
            months.dedup();
            let step = Span::new().try_years(rule.interval).ok();
            let mut year = date.first_of_year();
            'years: for _ in 0..2_400 {
                if !budget.take(period_cost(months.len())) {
                    break;
                }
                let candidates: Vec<Date> = months
                    .iter()
                    .filter_map(|&m| Date::new(year.year(), m, 1).ok())
                    .flat_map(|first| month_days(first, rule, date.day()))
                    .collect();
                for d in set_positions(candidates, &rule.by_set_pos) {
                    if !push(d, &mut out) {
                        break 'years;
                    }
                }
                match step.and_then(|s| year.checked_add(s).ok()) {
                    Some(y) if y.to_datetime(time) <= horizon => year = y,
                    _ => break,
                }
            }
        }
        _ => {
            push(date, &mut out);
        }
    }
    out
}

// MARK: - Événements

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Attendee {
    pub name: Option<String>,
    pub email: Option<String>,
    pub status: String,
    pub organizer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Occurrence {
    pub uid: String,
    pub summary: String,
    pub start: ZonedDateTime,
    pub end: ZonedDateTime,
    pub all_day: bool,
    pub location: Option<String>,
    pub url: Option<String>,
    pub description: Option<String>,
    pub attendees: Vec<Attendee>,
    /// Occurrence of a recurring event (`RRULE`, or an occurrence moved with `RECURRENCE-ID`).
    pub recurring: bool,
}

fn mailto(v: &str) -> Option<String> {
    let lower = v.to_ascii_lowercase();
    let e = lower.strip_prefix("mailto:").map(|_| &v[7..]).unwrap_or(v).trim();
    e.contains('@').then(|| e.to_string())
}

fn status(s: Option<&str>) -> String {
    match s.map(|x| x.to_ascii_uppercase()).as_deref() {
        Some("ACCEPTED") => "accepted",
        Some("DECLINED") => "declined",
        Some("TENTATIVE") => "tentative",
        Some("NEEDS-ACTION") => "pending",
        _ => "unknown",
    }
    .into()
}

fn get<'a>(ev: &'a [Prop], name: &str) -> Option<&'a Prop> {
    ev.iter().find(|p| p.name == name)
}

fn text(ev: &[Prop], name: &str) -> Option<String> {
    get(ev, name).map(|p| unescape(&p.value).trim().to_string()).filter(|s| !s.is_empty())
}

/// Most attendees read from one event, the first ones (what the core keeps).
const MAX_ATTENDEES: usize = 500;

fn attendees(ev: &[Prop]) -> Vec<Attendee> {
    let org = get(ev, "ORGANIZER");
    let org_email = org.and_then(|o| mailto(&o.value));
    let mut out: Vec<Attendee> = ev
        .iter()
        .filter(|p| p.name == "ATTENDEE")
        .take(MAX_ATTENDEES)
        .map(|p| {
            let email = mailto(&p.value);
            Attendee {
                name: p.param("CN").map(|c| c.trim().to_string()).filter(|c| !c.is_empty()),
                organizer: email.is_some() && email == org_email,
                email,
                status: status(p.param("PARTSTAT")),
            }
        })
        .collect();
    // L'organisateur n'est pas toujours listé parmi les participants.
    if let (Some(o), Some(e)) = (org, &org_email)
        && !out.iter().any(|a| a.email.as_ref() == Some(e))
    {
        out.insert(
            0,
            Attendee { name: o.param("CN").map(String::from), email: Some(e.clone()), status: "accepted".into(), organizer: true },
        );
    }
    out
}

/// A text of an event, cut: it is copied into every occurrence, and the core keeps less of it.
fn short_text(ev: &[Prop], name: &str) -> Option<String> {
    text(ev, name).map(|t| t.chars().take(4000).collect())
}

fn occurrence_of(ev: &[Prop], start: ZonedDateTime, end: ZonedDateTime, all_day: bool) -> Occurrence {
    Occurrence {
        uid: text(ev, "UID").unwrap_or_default(),
        summary: short_text(ev, "SUMMARY").unwrap_or_default(),
        start,
        end,
        all_day,
        location: short_text(ev, "LOCATION"),
        url: short_text(ev, "URL"),
        description: short_text(ev, "DESCRIPTION"),
        attendees: attendees(ev),
        recurring: false,
    }
}

/// Warns about a recurrence rule part that is not expanded at most once a day per event (the
/// calendar is read on every planning refresh).
fn warn_unsupported(uid: &str, part: &str) {
    static WARNED: std::sync::LazyLock<crate::log::RateLimiter> = std::sync::LazyLock::new(|| crate::log::RateLimiter::new(86_400));
    if WARNED.allow(uid) {
        crate::log::warn(&format!(
            "calendar: event {uid}: the recurrence rule part {part} is not supported, only the first occurrence is listed"
        ));
    }
}

/// Warns that a recurrence was too much work to expand, at most once a day (a calendar made to
/// cost much work holds many such events), naming the event that was being expanded.
fn warn_budget(uid: &str) {
    static WARNED: std::sync::LazyLock<crate::log::RateLimiter> = std::sync::LazyLock::new(|| crate::log::RateLimiter::new(86_400));
    if WARNED.allow("budget") {
        let uid: String = uid.chars().take(200).collect();
        crate::log::warn(&format!("calendar: event {uid}: too much work to expand its recurrence, some occurrences are left out"));
    }
}

/// Most occurrences kept from one source: ten times what is sent to the core.
const MAX_OCCURRENCES: usize = 2_000;

/// Keeps the [`MAX_OCCURRENCES`] earliest, all-day events (never sent) after the others.
fn keep_earliest(occurrences: &mut Vec<Occurrence>) {
    occurrences.sort_by_key(|o| (o.all_day, o.start.timestamp()));
    occurrences.truncate(MAX_OCCURRENCES);
}

/// Occurrences des événements de `components` qui chevauchent [from, to].
///
/// `components` are the events of one source: they share its recurrence budget and its
/// [`MAX_OCCURRENCES`].
pub(crate) fn expand(components: &[Vec<Prop>], from: &ZonedDateTime, to: &ZonedDateTime) -> Vec<Occurrence> {
    // Occurrences modifiées : (UID, début d'origine) → composant de remplacement.
    let mut overrides: std::collections::HashMap<String, std::collections::HashMap<DateTime, &Vec<Prop>>> = Default::default();
    for ev in components {
        if let (Some(uid), Some(rid)) = (text(ev, "UID"), get(ev, "RECURRENCE-ID").and_then(prop_time)) {
            overrides.entry(uid).or_default().insert(rid.to_local().map(|l| l.datetime()).unwrap_or(rid.naive), ev);
        }
    }
    let no_override = std::collections::HashMap::new();
    let mut source_left = SOURCE_BUDGET;
    let mut out = vec![];
    for ev in components {
        if get(ev, "RECURRENCE-ID").is_some() {
            continue; // traité avec son événement principal
        }
        let Some(dtstart) = get(ev, "DTSTART").and_then(prop_time) else { continue };
        let duration = match (get(ev, "DTEND").and_then(prop_time), get(ev, "DURATION").and_then(|d| parse_duration(&d.value))) {
            (Some(end), _) => dtstart.naive.duration_until(end.naive),
            (None, Some(d)) => d,
            (None, None) if dtstart.date_only => SignedDuration::from_hours(24),
            _ => SignedDuration::ZERO,
        };
        let uid = text(ev, "UID").unwrap_or_default();
        let cancelled = |e: &[Prop]| text(e, "STATUS").map(|s| s.eq_ignore_ascii_case("CANCELLED")).unwrap_or(false);
        // Read once, not per occurrence: an event can have very many properties.
        let event_cancelled = cancelled(ev);
        let series_overrides = overrides.get(&uid).unwrap_or(&no_override);
        let exdates: std::collections::HashSet<DateTime> = ev
            .iter()
            .filter(|p| p.name == "EXDATE")
            .flat_map(|p| p.value.split(',').filter_map(|v| parse_time(v, p.param("TZID"))).collect::<Vec<_>>())
            .filter_map(|t| t.to_local().map(|l| l.datetime()))
            .collect();
        let recurring = get(ev, "RRULE").is_some();
        let starts: Vec<DateTime> = match get(ev, "RRULE").and_then(|r| parse_rrule(&r.value)) {
            Some(mut rule) => {
                if let Some(part) = &rule.unsupported {
                    warn_unsupported(&uid, part);
                }
                // Horizon dans l'heure du fuseau de l'événement (large d'un jour pour les décalages).
                let horizon = to.datetime().checked_add(SignedDuration::from_hours(24)).unwrap_or(DateTime::MAX);
                // A floating start is read in the system time zone (`localize`), so its UNTIL too.
                let zone = match &dtstart.zone {
                    Zone::Utc => TimeZone::UTC,
                    Zone::Floating => TimeZone::system(),
                    Zone::Tz(z) => z.clone(),
                };
                if let Some(until) = &mut rule.until {
                    *until = IcalTime { naive: until_wall_clock(until, &zone), zone: dtstart.zone.clone(), date_only: until.date_only };
                }
                // Window start in the same terms, early enough for an occurrence that started before
                // `from` and still runs, or that was moved into the window from an earlier date.
                let mut window_start = from.datetime().checked_sub(duration.abs()).ok().unwrap_or(DateTime::MIN);
                window_start = window_start.checked_sub(SignedDuration::from_hours(24)).unwrap_or(DateTime::MIN);
                let mut budget = Budget::new(source_left.min(SERIES_BUDGET));
                let granted = budget.left;
                // Events sharing one UID read the same overrides again: that costs steps too.
                let read_overrides = budget.take(series_overrides.len());
                for (original, ov) in series_overrides.iter().filter(|_| read_overrides) {
                    let moved = get(ov, "DTSTART").and_then(prop_time).and_then(|t| t.to_local());
                    let ends_after_from = moved.and_then(|m| m.checked_add(duration.abs()).ok()).is_some_and(|e| e > *from);
                    if *original < window_start && ends_after_from {
                        // The override key is a local time: a day early covers the event's zone.
                        window_start = original.checked_sub(SignedDuration::from_hours(24)).unwrap_or(DateTime::MIN);
                    }
                }
                let starts = occurrences_between(dtstart.naive, &rule, window_start, horizon, 5_000, &mut budget);
                // What is left to do with each start counts against the source too.
                source_left = source_left.saturating_sub(granted - budget.left + starts.len());
                if budget.spent {
                    warn_budget(&uid);
                }
                starts
            }
            None => vec![dtstart.naive],
        };
        for s in starts {
            let Some(start) = localize(s, &dtstart.zone) else { continue };
            if exdates.contains(&start.datetime()) {
                continue;
            }
            let (source, start, end) = match series_overrides.get(&start.datetime()) {
                Some(ov) => {
                    if cancelled(ov) {
                        continue;
                    }
                    let os = get(ov, "DTSTART").and_then(prop_time).and_then(|t| t.to_local()).unwrap_or(start);
                    let Some(oe) =
                        get(ov, "DTEND").and_then(prop_time).and_then(|t| t.to_local()).or_else(|| os.checked_add(duration).ok())
                    else {
                        continue;
                    };
                    (*ov, os, oe)
                }
                None => {
                    if event_cancelled {
                        continue;
                    }
                    let Some(end) = start.checked_add(duration).ok() else { continue };
                    (ev, start, end)
                }
            };
            // Built only when it overlaps the window: building copies the event's texts.
            if end > *from && start < *to {
                out.push(Occurrence { recurring, ..occurrence_of(source, start, end, dtstart.date_only) });
                if out.len() >= 2 * MAX_OCCURRENCES {
                    keep_earliest(&mut out);
                }
            }
        }
    }
    if out.len() > MAX_OCCURRENCES {
        keep_earliest(&mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byday_rejects_non_ascii_and_invalid_ranks() {
        for token in ["中", "😀", "éM", "", "M", "abcMO", "+MO", "--1FR", "2147483648MO"] {
            assert!(parse_rrule(&format!("FREQ=WEEKLY;BYDAY={token}")).is_none(), "{token}");
        }
        let rule = parse_rrule("FREQ=MONTHLY;BYDAY=MO,2TU,-1FR").unwrap();
        assert_eq!(rule.by_day, [(None, Weekday::Monday), (Some(2), Weekday::Tuesday), (Some(-1), Weekday::Friday)]);
    }

    const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:daily-1\r\nSUMMARY:Daily ORION\r\nDTSTART;TZID=Europe/Paris:20261123T093000\r\nDTEND;TZID=Europe/Paris:20261123T094500\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR\r\nEXDATE;TZID=Europe/Paris:20261125T093000\r\nORGANIZER;CN=Inès:mailto:ines@exemple.fr\r\nATTENDEE;CN=\"Martin, Paul\";PARTSTAT=ACCEPTED:mailto:paul@exemple.fr\r\nATTENDEE;PARTSTAT=TENTATIVE:mailto:moi@exemple.fr\r\nDESCRIPTION:Lien : https://meet\r\n .exemple.fr/abc\\, salle 2\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:rappel\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:daily-1\r\nRECURRENCE-ID;TZID=Europe/Paris:20261126T093000\r\nDTSTART;TZID=Europe/Paris:20261126T110000\r\nDTEND;TZID=Europe/Paris:20261126T111500\r\nSUMMARY:Daily ORION (décalée)\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:conge\r\nSUMMARY:Congé\r\nDTSTART;VALUE=DATE:20261124\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:revue\r\nSUMMARY:Revue Nova\r\nDTSTART:20261124T130000Z\r\nDURATION:PT1H\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn local(s: &str) -> ZonedDateTime {
        s.parse::<jiff::Timestamp>().unwrap().to_zoned_datetime(TimeZone::system())
    }

    fn at(y: i16, m: i8, d: i8, h: i8, min: i8) -> DateTime {
        jiff::civil::date(y, m, d).at(h, min, 0, 0)
    }

    #[test]
    fn analyse_des_proprietes() {
        let p = parse_prop("ATTENDEE;CN=\"Martin, Paul\";PARTSTAT=ACCEPTED:mailto:paul@exemple.fr").unwrap();
        assert_eq!(p.param("cn"), Some("Martin, Paul"));
        assert_eq!(p.value, "mailto:paul@exemple.fr");
        assert_eq!(unescape("a\\, b\\nc"), "a, b\nc");
        assert_eq!(parse_duration("PT1H30M"), Some(SignedDuration::from_mins(90)));
        assert_eq!(parse_duration("-P1D"), Some(SignedDuration::from_hours(-24)));
        assert!(resolve_tz("Romance Standard Time").is_some());
        assert!(resolve_tz("/freeassociation.sourceforge.net/Tzfile/Europe/Paris").is_some());
    }

    #[test]
    fn series_that_started_long_ago_are_still_listed() {
        let event = |rrule: &str| {
            format!(
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:old\r\nSUMMARY:Point quotidien\r\nDTSTART:20050103T090000Z\r\n\
DURATION:PT15M\r\nRRULE:{rrule}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            )
        };
        let week = |rrule: &str| {
            let occ = expand(&vevents(&event(rrule)), &local("2026-11-23T00:00:00Z"), &local("2026-11-30T00:00:00Z"));
            occ.iter().map(|o| o.start.with_time_zone(TimeZone::UTC).strftime("%m-%d %H:%M").to_string()).collect::<Vec<_>>()
        };
        // More than 5,000 occurrences before the window: 21 years of a daily, of working days.
        let all_week = ["11-23 09:00", "11-24 09:00", "11-25 09:00", "11-26 09:00", "11-27 09:00", "11-28 09:00", "11-29 09:00"];
        assert_eq!(week("FREQ=DAILY"), all_week);
        assert_eq!(week("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"), all_week[..5]);
        assert_eq!(week("FREQ=DAILY;INTERVAL=3"), ["11-24 09:00", "11-27 09:00"]);
        assert_eq!(week("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO"), ["11-23 09:00"]);
        // COUNT still counts the occurrences before the window: the 8,000th is on 2026-11-28.
        assert_eq!(week("FREQ=DAILY;COUNT=8000"), all_week[..6]);
        // A moved occurrence whose original date is before the window, moved into it, is listed.
        let moved = event("FREQ=WEEKLY;BYDAY=MO").replace(
            "END:VCALENDAR",
            "BEGIN:VEVENT\r\nUID:old\r\nRECURRENCE-ID:20261109T090000Z\r\nDTSTART:20261125T140000Z\r\n\
DURATION:PT15M\r\nSUMMARY:Point déplacé\r\nEND:VEVENT\r\nEND:VCALENDAR",
        );
        let occ = expand(&vevents(&moved), &local("2026-11-23T00:00:00Z"), &local("2026-11-30T00:00:00Z"));
        let mut titles: Vec<&str> = occ.iter().map(|o| o.summary.as_str()).collect();
        titles.sort();
        assert_eq!(titles, ["Point déplacé", "Point quotidien"]);
    }

    #[test]
    fn unbalanced_nested_components_only_affect_their_own_event() {
        let ics = "BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261123T090000Z\r\nSUMMARY:Point budget\r\n\
BEGIN:VALARM\r\nTRIGGER:-PT15M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20261124T090000Z\r\nSUMMARY:Atelier Nova\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nEND:VALARM\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nDTSTART:20261125T090000Z\r\nSUMMARY:Revue Orion\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";
        let comps = vevents(ics);
        assert_eq!(comps.len(), 4);
        // The event after an unclosed VALARM, and the one after stray END:VALARM lines, keep their properties.
        assert!(comps[1].iter().any(|p| p.name == "DTSTART" && p.value == "20261124T090000Z"));
        assert!(comps[3].iter().any(|p| p.name == "DTSTART" && p.value == "20261125T090000Z"));
        let occ = expand(&comps, &local("2026-11-23T00:00:00Z"), &local("2026-11-28T00:00:00Z"));
        let titles: Vec<&str> = occ.iter().map(|o| o.summary.as_str()).collect();
        assert_eq!(titles, ["Point budget", "Atelier Nova", "Revue Orion"]);
    }

    #[test]
    fn recurrences_exceptions_et_annulations() {
        let comps = vevents(ICS);
        assert_eq!(comps.len(), 4);
        let occ = expand(&comps, &local("2026-11-23T00:00:00+01:00"), &local("2026-11-28T00:00:00+01:00"));
        let paris = resolve_tz("Europe/Paris").unwrap();
        let titles: Vec<(String, String)> =
            occ.iter().map(|o| (o.summary.clone(), o.start.with_time_zone(paris.clone()).strftime("%d %H:%M").to_string())).collect();
        // Lundi, mardi, (mercredi exclu), jeudi décalé, vendredi ; congé (journée entière) ; revue annulée.
        assert!(titles.contains(&("Daily ORION".into(), "23 09:30".into())));
        assert!(titles.contains(&("Daily ORION".into(), "24 09:30".into())));
        assert!(!titles.iter().any(|t| t.1 == "25 09:30"));
        assert!(titles.contains(&("Daily ORION (décalée)".into(), "26 11:00".into())));
        assert!(titles.contains(&("Daily ORION".into(), "27 09:30".into())));
        assert!(occ.iter().any(|o| o.summary == "Congé" && o.all_day));
        assert!(!occ.iter().any(|o| o.summary == "Revue Nova"));
        // Every occurrence of the daily, the moved one included, belongs to its series.
        assert!(occ.iter().filter(|o| o.uid == "daily-1").all(|o| o.recurring));
        assert!(occ.iter().any(|o| o.summary == "Daily ORION (décalée)" && o.recurring));
        assert!(!occ.iter().find(|o| o.summary == "Congé").unwrap().recurring);
        let d = occ.iter().find(|o| o.summary == "Daily ORION").unwrap();
        assert_eq!(d.description.as_deref(), Some("Lien : https://meet.exemple.fr/abc, salle 2"));
        assert_eq!(d.start.duration_until(&d.end).as_mins(), 15);
        assert_eq!(d.attendees.len(), 3);
        assert!(d.attendees[0].organizer && d.attendees[0].name.as_deref() == Some("Inès"));
        assert_eq!(d.attendees[1].status, "accepted");
        assert_eq!(d.attendees[2].status, "tentative");
    }

    #[test]
    fn regles_mensuelles() {
        let start = at(2026, 1, 30, 14, 0);
        let horizon = at(2026, 6, 1, 0, 0);
        // Dernier vendredi du mois.
        let r = parse_rrule("FREQ=MONTHLY;BYDAY=-1FR").unwrap();
        let o = occurrences(start, &r, horizon, 100);
        assert_eq!(month_and_day(&o), vec!["01-30", "02-27", "03-27", "04-24", "05-29"]);
        // Le 31 : les mois courts sont sautés.
        let r = parse_rrule("FREQ=MONTHLY;BYMONTHDAY=31;COUNT=3").unwrap();
        let s31 = at(2026, 1, 31, 9, 0);
        assert_eq!(occurrences(s31, &r, horizon, 100).len(), 3);
        // Quotidien tous les 2 jours jusqu'à une date.
        let r = parse_rrule("FREQ=DAILY;INTERVAL=2;UNTIL=20260205T000000Z").unwrap();
        assert_eq!(occurrences(start, &r, horizon, 100).len(), 3);
    }

    /// Starts, as wall-clock times in `tz`, of the occurrences of a one-event calendar.
    fn starts_in(dtstart: &str, rrule: &str, tz: &str) -> Vec<String> {
        let ics = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:serie\r\nSUMMARY:Point Nova\r\nDTSTART;TZID={tz}:{dtstart}\r\nDURATION:PT30M\r\nRRULE:{rrule}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let zone = resolve_tz(tz).unwrap();
        let occ = expand(&vevents(&ics), &local("2026-10-01T00:00:00Z"), &local("2027-01-31T00:00:00Z"));
        occ.iter().map(|o| o.start.with_time_zone(zone.clone()).strftime("%m-%d %H:%M").to_string()).collect()
    }

    #[test]
    fn a_utc_until_is_an_instant_in_every_event_zone() {
        // RFC 5545 §3.3.10: with a TZID, UNTIL is in UTC; here it is the last occurrence itself.
        let weekly = ["11-03 09:30", "11-10 09:30", "11-17 09:30", "11-24 09:30"];
        assert_eq!(starts_in("20261103T093000", "FREQ=WEEKLY;UNTIL=20261124T083000Z", "Europe/Paris"), weekly);
        assert_eq!(starts_in("20261103T093000", "FREQ=WEEKLY;UNTIL=20261124T003000Z", "Asia/Tokyo"), weekly);
        assert_eq!(starts_in("20261103T093000", "FREQ=WEEKLY;UNTIL=20261124T143000Z", "America/New_York"), weekly);
        // West of UTC, a bound one hour before the 22:00 occurrence of 24 November excludes it.
        assert_eq!(starts_in("20261122T220000", "FREQ=DAILY;UNTIL=20261125T020000Z", "America/New_York"), ["11-22 22:00", "11-23 22:00"]);
        // Across a daylight saving change: 09:30 in Paris is 07:30 UTC in summer, 08:30 in winter.
        assert_eq!(
            starts_in("20261020T093000", "FREQ=WEEKLY;UNTIL=20261103T083000Z", "Europe/Paris"),
            ["10-20 09:30", "10-27 09:30", "11-03 09:30"]
        );
    }

    #[test]
    fn until_wall_clock_reads_a_utc_bound_in_the_event_zone() {
        let paris = resolve_tz("Europe/Paris").unwrap();
        let new_york = resolve_tz("America/New_York").unwrap();
        let utc = parse_time("20261124T083000Z", None).unwrap();
        assert_eq!(until_wall_clock(&utc, &paris), at(2026, 11, 24, 9, 30));
        assert_eq!(until_wall_clock(&utc, &new_york), at(2026, 11, 24, 3, 30));
        assert_eq!(until_wall_clock(&utc, &TimeZone::UTC), at(2026, 11, 24, 8, 30));
        // A floating or date-only bound is already a wall-clock time.
        for floating in ["20261124T083000", "20261124"] {
            let t = parse_time(floating, None).unwrap();
            assert_eq!(until_wall_clock(&t, &paris), t.naive, "{floating}");
        }
    }

    fn days_of(first: Date, rule: &str) -> Vec<i8> {
        month_days(first, &parse_rrule(rule).unwrap(), 1).iter().map(|d| d.day()).collect()
    }

    fn month_and_day(o: &[DateTime]) -> Vec<String> {
        o.iter().map(|d| d.strftime("%m-%d").to_string()).collect()
    }

    #[test]
    fn negative_bymonthday_counts_from_the_end_and_skips_missing_days() {
        let feb = jiff::civil::date(2026, 2, 1);
        let apr = jiff::civil::date(2026, 4, 1);
        assert_eq!(days_of(feb, "FREQ=MONTHLY;BYMONTHDAY=-1"), vec![28]);
        assert_eq!(days_of(apr, "FREQ=MONTHLY;BYMONTHDAY=-1"), vec![30]);
        assert_eq!(days_of(feb, "FREQ=MONTHLY;BYMONTHDAY=-28"), vec![1]);
        assert_eq!(days_of(feb, "FREQ=MONTHLY;BYMONTHDAY=-31"), Vec::<i8>::new());
        assert_eq!(days_of(apr, "FREQ=MONTHLY;BYMONTHDAY=-40"), Vec::<i8>::new());
        assert_eq!(days_of(apr, "FREQ=MONTHLY;BYMONTHDAY=0"), Vec::<i8>::new());
        assert_eq!(days_of(apr, "FREQ=MONTHLY;BYMONTHDAY=-2147483648"), Vec::<i8>::new());
        assert_eq!(days_of(apr, "FREQ=MONTHLY;BYMONTHDAY=31,2147483647"), Vec::<i8>::new());
        assert_eq!(days_of(feb, "FREQ=MONTHLY;BYMONTHDAY=-31,-1,15"), vec![15, 28]);
        // Through the recurrence: day -31 exists only in 31-day months.
        let start = at(2026, 1, 1, 9, 0);
        let horizon = at(2026, 5, 15, 0, 0);
        let o = occurrences(start, &parse_rrule("FREQ=MONTHLY;BYMONTHDAY=-31").unwrap(), horizon, 100);
        assert_eq!(month_and_day(&o), vec!["01-01", "03-01", "05-01"]);
    }

    fn dates(o: &[DateTime]) -> Vec<String> {
        o.iter().map(|d| d.strftime("%Y-%m-%d").to_string()).collect()
    }

    #[test]
    fn bysetpos_picks_from_the_candidates_of_each_period() {
        let start = at(2026, 1, 30, 14, 0);
        let horizon = at(2026, 6, 1, 0, 0);
        let run = |rule: &str| month_and_day(&occurrences(start, &parse_rrule(rule).unwrap(), horizon, 100));
        // The last working day of the month: one meeting a month, not every weekday.
        assert_eq!(run("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3"), ["01-30", "02-27", "03-31"]);
        assert_eq!(run("FREQ=MONTHLY;BYDAY=FR;BYSETPOS=-1"), ["01-30", "02-27", "03-27", "04-24", "05-29"]);
        // First and last working day; the first of January is before DTSTART, so not listed.
        assert_eq!(run("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1,-1;COUNT=4"), ["01-30", "02-02", "02-27", "03-02"]);
        // The second-to-last day of the month among the 1st, 15th and last.
        assert_eq!(run("FREQ=MONTHLY;BYMONTHDAY=1,15,-1;BYSETPOS=-2;COUNT=2"), ["02-15", "03-15"]);
        // A position past the candidates gives nothing for that period.
        assert!(run("FREQ=MONTHLY;BYDAY=MO;BYSETPOS=6").is_empty());
        // Weekly: the last of Monday and Thursday is Thursday.
        let monday = at(2026, 2, 2, 9, 0);
        let weekly = occurrences(monday, &parse_rrule("FREQ=WEEKLY;BYDAY=MO,TH;BYSETPOS=-1;COUNT=2").unwrap(), horizon, 100);
        assert_eq!(month_and_day(&weekly), ["02-05", "02-12"]);
        // Yearly: the last Monday of March and September together is in September.
        let yearly = parse_rrule("FREQ=YEARLY;BYMONTH=3,9;BYDAY=MO;BYSETPOS=-1").unwrap();
        assert_eq!(dates(&occurrences(at(2026, 3, 2, 9, 0), &yearly, at(2028, 1, 1, 0, 0), 100)), ["2026-09-28", "2027-09-27"]);
    }

    #[test]
    fn bymonth_limits_the_months_of_a_rule() {
        let start = at(2026, 1, 15, 9, 0);
        let horizon = at(2027, 2, 1, 0, 0);
        let run = |rule: &str| dates(&occurrences(start, &parse_rrule(rule).unwrap(), horizon, 100));
        let quarterly = ["2026-01-15", "2026-04-15", "2026-07-15", "2026-10-15", "2027-01-15"];
        assert_eq!(run("FREQ=MONTHLY;BYMONTH=1,4,7,10"), quarterly);
        assert_eq!(run("FREQ=MONTHLY;BYMONTH=10,1,7,4;BYMONTHDAY=15"), quarterly);
        // Yearly: every listed month, not only DTSTART's.
        let march = at(2026, 3, 15, 9, 0);
        let yearly = parse_rrule("FREQ=YEARLY;BYMONTH=3,9;BYMONTHDAY=15").unwrap();
        assert_eq!(dates(&occurrences(march, &yearly, horizon, 100)), ["2026-03-15", "2026-09-15"]);
        let fourth_thursday = parse_rrule("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH").unwrap();
        assert_eq!(
            dates(&occurrences(at(2026, 11, 26, 9, 0), &fourth_thursday, at(2028, 12, 31, 0, 0), 100)),
            ["2026-11-26", "2027-11-25", "2028-11-23"]
        );
        // Daily and weekly rules are filtered by month.
        let late_january = at(2026, 1, 30, 9, 0);
        assert_eq!(
            dates(&occurrences(late_january, &parse_rrule("FREQ=DAILY;BYMONTH=1").unwrap(), at(2026, 3, 1, 0, 0), 100)),
            ["2026-01-30", "2026-01-31"]
        );
        let weekly = parse_rrule("FREQ=WEEKLY;BYMONTH=1").unwrap();
        assert_eq!(dates(&occurrences(at(2026, 1, 19, 9, 0), &weekly, at(2026, 3, 1, 0, 0), 100)), ["2026-01-19", "2026-01-26"]);
        // A daily rule with BYMONTHDAY is filtered too, instead of listing every day.
        let daily = parse_rrule("FREQ=DAILY;BYMONTHDAY=1,-1").unwrap();
        assert_eq!(dates(&occurrences(start, &daily, at(2026, 3, 2, 0, 0), 100)), ["2026-01-31", "2026-02-01", "2026-02-28", "2026-03-01"]);
    }

    #[test]
    fn byday_and_bymonthday_together_need_both() {
        // Friday the 13th, not every 13th.
        let rule = parse_rrule("FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13").unwrap();
        assert_eq!(
            dates(&occurrences(at(2026, 2, 13, 9, 0), &rule, at(2027, 1, 1, 0, 0), 100)),
            ["2026-02-13", "2026-03-13", "2026-11-13"]
        );
        let second_friday_13 = parse_rrule("FREQ=MONTHLY;BYDAY=2FR;BYMONTHDAY=13").unwrap();
        assert_eq!(
            dates(&occurrences(at(2026, 2, 13, 9, 0), &second_friday_13, at(2027, 1, 1, 0, 0), 100)),
            ["2026-02-13", "2026-03-13", "2026-11-13"]
        );
        assert!(days_of(jiff::civil::date(2026, 2, 1), "FREQ=MONTHLY;BYDAY=1FR;BYMONTHDAY=13").is_empty());
    }

    #[test]
    fn wkst_sets_the_weeks_of_a_biweekly_rule() {
        // RFC 5545 §3.8.5.3: the same rule, two week starts.
        let start = at(1997, 8, 5, 9, 0);
        let horizon = at(1997, 12, 31, 0, 0);
        let run = |rule: &str| month_and_day(&occurrences(start, &parse_rrule(rule).unwrap(), horizon, 100));
        assert_eq!(run("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO"), ["08-05", "08-10", "08-19", "08-24"]);
        assert_eq!(run("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU"), ["08-05", "08-17", "08-19", "08-31"]);
        assert_eq!(run("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU"), ["08-05", "08-10", "08-19", "08-24"]);
    }

    #[test]
    fn empty_rule_parts_are_skipped() {
        let rule = parse_rrule("FREQ=WEEKLY;BYDAY=MO;").unwrap();
        assert_eq!(rule.by_day, [(None, Weekday::Monday)]);
        assert!(parse_rrule(";FREQ=DAILY;;COUNT=2; ").is_some());
        assert_eq!(
            starts_in("20261102T093000", "FREQ=WEEKLY;BYDAY=MO;COUNT=3;", "Europe/Paris"),
            ["11-02 09:30", "11-09 09:30", "11-16 09:30"]
        );
    }

    #[test]
    fn invalid_bymonth_bysetpos_or_wkst_make_the_rule_unreadable() {
        for rule in [
            "FREQ=MONTHLY;BYMONTH=13",
            "FREQ=MONTHLY;BYMONTH=0",
            "FREQ=MONTHLY;BYMONTH=",
            "FREQ=MONTHLY;BYDAY=MO;BYSETPOS=0",
            "FREQ=MONTHLY;BYDAY=MO;BYSETPOS=367",
            "FREQ=MONTHLY;BYDAY=MO;BYSETPOS=x",
            "FREQ=WEEKLY;WKST=XX",
            "FREQ=WEEKLY;BYDAY",
        ] {
            assert!(parse_rrule(rule).is_none(), "{rule}");
        }
        let rule = parse_rrule("FREQ=YEARLY;BYMONTH=9,3;BYSETPOS=-366,+2;WKST=su").unwrap();
        assert_eq!((rule.by_month, rule.by_set_pos, rule.week_start), (vec![9, 3], vec![-366, 2], Some(Weekday::Sunday)));
    }

    #[test]
    fn a_rule_part_that_is_not_expanded_lists_only_the_first_occurrence() {
        let start = at(2026, 1, 5, 9, 0);
        let horizon = at(2026, 12, 31, 0, 0);
        for rule in [
            "FREQ=DAILY;BYHOUR=9,15",
            "FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO",
            "FREQ=YEARLY;BYYEARDAY=100",
            "FREQ=WEEKLY;BYMINUTE=0,30",
            "FREQ=MONTHLY;X-NOVA-SKIP=1",
        ] {
            let parsed = parse_rrule(rule).unwrap();
            assert!(parsed.unsupported.is_some(), "{rule}");
            assert_eq!(occurrences(start, &parsed, horizon, 100), [start], "{rule}");
        }
        assert_eq!(parse_rrule("FREQ=DAILY;BYHOUR=9").unwrap().unsupported.as_deref(), Some("BYHOUR"));
        // Through the calendar: one meeting, not one per day.
        assert_eq!(starts_in("20261102T093000", "FREQ=DAILY;BYHOUR=9,15", "Europe/Paris"), ["11-02 09:30"]);
    }

    #[test]
    fn recurrences_stop_at_the_last_representable_date() {
        let last = Date::MAX.at(9, 0, 0, 0);
        for rule in ["FREQ=DAILY", "FREQ=WEEKLY", "FREQ=MONTHLY", "FREQ=YEARLY", "FREQ=MONTHLY;BYMONTHDAY=-1"] {
            assert_eq!(occurrences(last, &parse_rrule(rule).unwrap(), DateTime::MAX, 10), vec![last], "{rule}");
        }
        let near = add_days(Date::MAX, -2).unwrap().at(9, 0, 0, 0);
        assert_eq!(occurrences(near, &parse_rrule("FREQ=DAILY").unwrap(), DateTime::MAX, 10).len(), 3);
        assert_eq!(days_of(Date::MAX.first_of_month(), "FREQ=MONTHLY;BYMONTHDAY=-1"), vec![31]);
    }

    #[test]
    fn extreme_rule_values_do_not_panic() {
        let start = at(2026, 1, 5, 9, 0);
        for rule in [
            "FREQ=DAILY;INTERVAL=9223372036854775807",
            "FREQ=WEEKLY;INTERVAL=9223372036854775807",
            "FREQ=MONTHLY;INTERVAL=9223372036854775807",
            "FREQ=YEARLY;INTERVAL=9223372036854775807",
            "FREQ=MONTHLY;INTERVAL=4294967295",
        ] {
            assert_eq!(occurrences(start, &parse_rrule(rule).unwrap(), DateTime::MAX, 10), vec![start], "{rule}");
        }
        let horizon = at(2027, 1, 1, 0, 0);
        for rule in ["FREQ=MONTHLY;BYDAY=-2147483648MO", "FREQ=MONTHLY;BYDAY=2147483647MO", "FREQ=DAILY;INTERVAL=7;BYDAY=TU"] {
            assert!(occurrences(start, &parse_rrule(rule).unwrap(), horizon, 10).is_empty(), "{rule}");
        }
        assert_eq!(parse_duration("P99999999999999999W"), None);
        assert_eq!(parse_duration("PT9223372036854775807S"), None);
        // An event lasting past the end of the calendar is skipped, not a panic.
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:long\r\nSUMMARY:Atelier\r\nDTSTART:20261124T130000Z\r\nDURATION:P99999999D\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(expand(&vevents(ics), &local("2026-11-23T00:00:00+01:00"), &local("2026-11-28T00:00:00+01:00")).is_empty());
    }

    #[test]
    fn durations_stop_at_the_old_bound() {
        assert_eq!(parse_duration("PT9223372036854775S"), Some(SignedDuration::from_secs(9_223_372_036_854_775)));
        assert_eq!(parse_duration("-PT9223372036854775S"), Some(SignedDuration::from_secs(-9_223_372_036_854_775)));
        assert_eq!(parse_duration("PT9223372036854776S"), None);
        assert_eq!(parse_duration("P15250284452W"), Some(SignedDuration::from_secs(15_250_284_452 * 7 * 86_400)));
        assert_eq!(parse_duration("P15250284453W"), None);
        assert_eq!(parse_duration("P1D2"), Some(SignedDuration::from_hours(24)));
        assert_eq!(parse_duration("PT"), Some(SignedDuration::ZERO));
        assert_eq!(parse_duration("P1M"), None);
        assert_eq!(parse_duration("1D"), None);
    }

    #[test]
    fn dates_and_times_are_fixed_width() {
        let t = parse_time("20261123T093000", Some("Europe/Paris")).unwrap();
        assert_eq!(t.naive, at(2026, 11, 23, 9, 30));
        assert_eq!(t.zone, Zone::Tz(resolve_tz("Europe/Paris").unwrap()));
        assert!(!t.date_only);
        let d = parse_time("20261124", None).unwrap();
        assert_eq!((d.naive, d.zone, d.date_only), (at(2026, 11, 24, 0, 0), Zone::Floating, true));
        assert_eq!(parse_time("20261124T130000Z", Some("Europe/Paris")).unwrap().zone, Zone::Utc);
        assert_eq!(parse_time("20261124T130000", Some("Nowhere/Unknown")).unwrap().zone, Zone::Floating);
        for bad in [
            "2026112",
            "20261323",
            "20261131",
            "+2026112",
            "20261124T0930",
            "20261124T093000+0100",
            "20261124 093000",
            "20261124T25000Z",
            "20261124T0930é0",
        ] {
            assert_eq!(parse_time(bad, None), None, "{bad}");
        }
    }

    #[test]
    fn legacy_and_windows_zone_names_resolve_without_a_system_database() {
        for name in ["Europe/Kiev", "Europe/Kyiv", "America/New_York", "Asia/Calcutta", "US/Eastern"] {
            assert!(TimeZoneDatabase::bundled().get(name).is_ok(), "{name}");
            assert!(resolve_tz(name).is_some(), "{name}");
        }
        assert_eq!(resolve_tz("FLE Standard Time").unwrap(), resolve_tz("Europe/Kiev").unwrap());
        assert!(resolve_tz("Nowhere/Unknown").is_none());
        assert!(resolve_tz("").is_none());
    }

    #[test]
    fn daylight_saving_gaps_and_folds_follow_rfc_5545() {
        let paris = Zone::Tz(resolve_tz("Europe/Paris").unwrap());
        let instant = |civil: DateTime| localize(civil, &paris).unwrap().timestamp().to_string();
        // 2026-03-29 02:30 does not exist in Paris: read with the offset before the gap (+01:00).
        assert_eq!(instant(at(2026, 3, 29, 2, 30)), "2026-03-29T01:30:00Z");
        // 2026-10-25 02:30 happens twice in Paris: the first one (+02:00).
        assert_eq!(instant(at(2026, 10, 25, 2, 30)), "2026-10-25T00:30:00Z");
        assert_eq!(instant(at(2026, 7, 1, 9, 0)), "2026-07-01T07:00:00Z");
        assert_eq!(localize(at(2026, 7, 1, 9, 0), &Zone::Utc).unwrap().timestamp().to_string(), "2026-07-01T09:00:00Z");
        // A weekly meeting at 02:30 keeps its occurrence on the day the clocks go forward.
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:nuit\r\nSUMMARY:Astreinte\r\nDTSTART;TZID=Europe/Paris:20260322T023000\r\nDURATION:PT30M\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let occ = expand(&vevents(ics), &local("2026-03-20T00:00:00Z"), &local("2026-04-10T00:00:00Z"));
        let starts: Vec<String> = occ.iter().map(|o| o.start.timestamp().to_string()).collect();
        assert_eq!(starts, ["2026-03-22T01:30:00Z", "2026-03-29T01:30:00Z", "2026-04-05T00:30:00Z"]);
    }

    fn calendar_of(events: impl IntoIterator<Item = String>) -> Vec<Vec<Prop>> {
        let body: String = events.into_iter().map(|e| format!("BEGIN:VEVENT\r\n{e}END:VEVENT\r\n")).collect();
        vevents(&format!("BEGIN:VCALENDAR\r\n{body}END:VCALENDAR\r\n"))
    }

    fn week_of(components: &[Vec<Prop>]) -> Vec<Occurrence> {
        expand(components, &local("2026-11-23T00:00:00Z"), &local("2026-11-30T00:00:00Z"))
    }

    #[test]
    fn rule_lists_are_deduplicated_and_capped() {
        let rule = parse_rrule("FREQ=MONTHLY;BYDAY=MO,mo,1TU,MO;BYMONTHDAY=3,3,-1;BYMONTH=2,2;BYSETPOS=1,1").unwrap();
        assert_eq!(rule.by_day, [(None, Weekday::Monday), (Some(1), Weekday::Tuesday)]);
        assert_eq!((rule.by_month_day, rule.by_month, rule.by_set_pos), (vec![3, -1], vec![2], vec![1]));
        for (part, value) in [("BYDAY", "MO"), ("BYMONTHDAY", "1"), ("BYMONTH", "1"), ("BYSETPOS", "1")] {
            let rule = |n: usize| parse_rrule(&format!("FREQ=MONTHLY;{part}={}", vec![value; n].join(",")));
            assert!(rule(MAX_LIST_VALUES).is_some(), "{part}");
            assert!(rule(MAX_LIST_VALUES + 1).is_none(), "{part}");
        }
    }

    #[test]
    fn the_expansion_of_a_series_stops_at_its_budget() {
        let start = at(1, 1, 1, 9, 0);
        let horizon = at(2026, 12, 1, 0, 0);
        for freq in ["DAILY", "WEEKLY"] {
            let rule = parse_rrule(&format!("FREQ={freq};COUNT=100000000")).unwrap();
            let mut budget = Budget::new(1_000);
            let found = occurrences_between(start, &rule, start, horizon, usize::MAX, &mut budget);
            assert!(budget.spent && found.len() <= 1_000, "{freq}: {}", found.len());
        }
        for freq in ["MONTHLY", "YEARLY"] {
            let rule = parse_rrule(&format!("FREQ={freq}")).unwrap();
            let mut budget = Budget::new(10);
            assert!(occurrences_between(start, &rule, start, horizon, usize::MAX, &mut budget).len() <= 10, "{freq}");
            assert!(budget.spent, "{freq}");
        }
    }

    /// Issue #896: many events that each take long to expand share one budget per source, and the
    /// other events of the source are still listed.
    #[test]
    fn costly_series_share_the_budget_of_their_source() {
        let costly = (0..2_000).map(|i| format!("UID:old-{i}\r\nDTSTART:00010101T090000Z\r\nRRULE:FREQ=DAILY;COUNT=100000000\r\n"));
        let once = "UID:revue\r\nSUMMARY:Revue Nova\r\nDTSTART:20261124T130000Z\r\nDURATION:PT1H\r\n".to_string();
        let components = calendar_of(costly.chain([once]));
        let started = std::time::Instant::now();
        let found = week_of(&components);
        // Without the budget: 2,000 times 740,000 days.
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "{:?}", started.elapsed());
        assert_eq!(found.iter().map(|o| o.summary.as_str()).collect::<Vec<_>>(), ["Revue Nova"]);
    }

    #[test]
    fn only_the_earliest_occurrences_of_a_source_are_kept() {
        let daily = (0..1_000).map(|i| format!("UID:daily-{i}\r\nDTSTART:20261101T090000Z\r\nDURATION:PT15M\r\nRRULE:FREQ=DAILY\r\n"));
        let holiday = (0..100).map(|i| format!("UID:conge-{i}\r\nDTSTART;VALUE=DATE:20261123\r\n"));
        let found = week_of(&calendar_of(holiday.chain(daily)));
        assert_eq!(found.len(), MAX_OCCURRENCES);
        assert!(found.iter().all(|o| !o.all_day), "all-day events are dropped first");
        // 7,000 timed occurrences in the week: the first two days are all there.
        assert_eq!(found.iter().filter(|o| o.start < local("2026-11-25T00:00:00Z")).count(), 2_000);
    }
}
