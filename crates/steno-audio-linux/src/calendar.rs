//! Calendrier : événements à venir et participants invités (préparation des réunions, noms des
//! intervenants). Lecture seule ; rien n'est écrit. L'équivalent d'EventKit sous Linux :
//!
//! 1. **Evolution Data Server** (GNOME Agenda, Evolution, comptes en ligne Google / Microsoft 365
//!    / Nextcloud de GNOME) : cache local des calendriers distants
//!    (`~/.cache/evolution/calendar/<source>/cache.db`) et calendriers locaux
//!    (`~/.local/share/evolution/calendar/<source>/calendar.ics`), noms lus dans
//!    `~/.config/evolution/sources/<source>.source` ;
//! 2. **fichiers ou adresses `.ics`** listés dans `~/.local/share/Steno/calendars.txt` (une
//!    entrée par ligne : chemin ou adresse https, `#` pour un commentaire) — par exemple
//!    l'adresse iCal secrète d'un agenda Google ou un calendrier Outlook publié. Les adresses
//!    sont relues au plus toutes les 10 minutes.
//!
//! Addresses are fetched in a background thread ([`UrlCache`]): a calendar request waits at most
//! a few seconds for them, then uses the last copy of each, so an unreachable address never makes
//! the request time out. After a failure an address is tried again 1, 5, then 15 minutes later.
//!
//! Addresses are only fetched over HTTPS (`webcal://` is an alias of `https://`): a secret
//! calendar address carries its secret in the URL, so a plain `http://` entry is ignored, with a
//! warning in the log naming only its host (`entry_source`).
//!
//! « moi » : participant dont l'adresse est celle d'un compte en ligne de GNOME
//! (`~/.config/goa-1.0/accounts.conf`) ou de `STENO_EMAIL`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jiff::ZonedDateTime;

use steno_audio_common::ical;
use steno_protocol::{CalendarAttendee, CalendarEvent, PermissionValue, iso8601};

/// Largest calendar source read, in bytes: a `.ics` file or address, or the events of one Evolution
/// Data Server cache. Years of a busy calendar fit many times over. A larger one is left out.
const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// Largest `calendars.txt` read, in bytes. A larger one is left out.
const MAX_LIST_BYTES: u64 = 64 * 1024;
/// Most entries read from `calendars.txt`: the first ones are kept.
const MAX_LIST_ENTRIES: usize = 100;

/// The text `reader` holds, when it is UTF-8 of at most `max` bytes (at most `max + 1` are read).
pub(crate) fn read_bounded_text(reader: impl Read, max: u64) -> Result<String, &'static str> {
    let mut buf = Vec::new();
    reader.take(max.saturating_add(1)).read_to_end(&mut buf).ok().ok_or("unreadable")?;
    if buf.len() as u64 > max {
        return Err("too large");
    }
    String::from_utf8(buf).ok().ok_or("not UTF-8")
}

/// The text of the file at `path`, read as [`read_bounded_text`] does; `None` when there is none.
/// Any other failure is logged at most once an hour per `what` and per reason, without the path.
fn read_source_file(path: &Path, max: u64, what: &str) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    read_bounded_text(file, max).map_err(|why| warn_source(what, why, max)).ok()
}

/// Notes in the log that a calendar source is left out, at most once an hour per source kind and
/// reason (the calendar is read on every planning refresh). Never its path or address.
fn warn_source(what: &str, why: &str, max: u64) {
    static WARNED: std::sync::LazyLock<steno_audio_common::log::RateLimiter> =
        std::sync::LazyLock::new(|| steno_audio_common::log::RateLimiter::new(3600));
    if WARNED.allow(&format!("{what}/{why}")) {
        let why = if why == "too large" { format!("over {} KB", max / 1024) } else { why.to_string() };
        steno_audio_common::log::warn(&format!("calendar: {what} left out ({why})"));
    }
}

struct Source {
    name: Option<String>,
    text: String,
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_default()
}

fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| home().join(".config"))
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| home().join(".cache"))
}

fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| home().join(".local/share"))
}

/// Liste des `.ics` de l'utilisateur.
pub(crate) fn list_file() -> PathBuf {
    match std::env::var("STENO_HOME") {
        Ok(h) if !h.is_empty() => PathBuf::from(h).join("calendars.txt"),
        _ => data_dir().join("Steno").join("calendars.txt"),
    }
}

fn user_entries() -> Vec<String> {
    read_source_file(&list_file(), MAX_LIST_BYTES, "calendars.txt").map(|s| list_entries(&s)).unwrap_or_default()
}

/// The entries of a `calendars.txt`: one per line, trimmed, without blank lines and `#` comments,
/// the first [`MAX_LIST_ENTRIES`] only.
pub(crate) fn list_entries(text: &str) -> Vec<String> {
    let entries: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect();
    if entries.len() > MAX_LIST_ENTRIES {
        warn_source("calendars.txt entries", "beyond the first 100", 0);
    }
    entries.into_iter().take(MAX_LIST_ENTRIES).collect()
}

/// `DisplayName=…` de la section `[Data Source]` d'un fichier `.source` d'EDS.
pub(crate) fn source_display_name(text: &str) -> Option<String> {
    let mut in_main = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_main = l == "[Data Source]";
        } else if in_main && let Some(v) = l.strip_prefix("DisplayName=") {
            return Some(v.trim().to_string()).filter(|v| !v.is_empty());
        }
    }
    None
}

/// Adresses des comptes en ligne de GNOME.
pub(crate) fn goa_emails(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| matches!(k.trim(), "Identity" | "PresentationIdentity" | "EmailAddress"))
        .map(|(_, v)| v.trim().to_lowercase())
        .filter(|v| v.contains('@'))
        .collect()
}

fn my_emails() -> Vec<String> {
    let mut v = std::fs::read_to_string(config_dir().join("goa-1.0/accounts.conf")).map(|t| goa_emails(&t)).unwrap_or_default();
    if let Ok(e) = std::env::var("STENO_EMAIL") {
        v.extend(e.split(',').map(|x| x.trim().to_lowercase()).filter(|x| x.contains('@')));
    }
    v
}

fn eds_name(uid: &str) -> Option<String> {
    std::fs::read_to_string(config_dir().join("evolution/sources").join(format!("{uid}.source"))).ok().and_then(|t| source_display_name(&t))
}

/// Composants iCalendar d'un cache SQLite d'EDS (toutes colonnes texte qui en contiennent).
fn read_eds_cache(path: &Path) -> Option<String> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .ok()?;
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .ok()?
        .query_map([], |r| r.get(0))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let mut out = String::new();
    let max = usize::try_from(MAX_SOURCE_BYTES).unwrap_or(usize::MAX);
    for t in tables {
        let Ok(mut stmt) = conn.prepare(&format!("SELECT * FROM \"{}\"", t.replace('"', ""))) else { continue };
        let cols: Vec<String> = stmt.column_names().map(|c| c.to_string()).collect();
        // ECacheState = 3 : supprimé localement, pas encore synchronisé.
        let state_col = cols.iter().position(|c| c.eq_ignore_ascii_case("ECacheState"));
        let Ok(mut rows) = stmt.query([]) else { continue };
        while let Ok(Some(row)) = rows.next() {
            if let Some(i) = state_col
                && row.get::<_, i64>(i).ok() == Some(3)
            {
                continue;
            }
            for i in 0..cols.len() {
                if let Ok(s) = row.get::<_, String>(i)
                    && s.contains("BEGIN:VEVENT")
                {
                    if out.len() + s.len() + 1 > max {
                        warn_source("an Evolution calendar cache", "too large", MAX_SOURCE_BYTES);
                        return None;
                    }
                    out.push_str(&s);
                    out.push('\n');
                }
            }
        }
    }
    Some(out)
}

fn eds_sources() -> Vec<Source> {
    let mut out = vec![];
    for (base, file) in [(cache_dir().join("evolution/calendar"), "cache.db"), (data_dir().join("evolution/calendar"), "calendar.ics")] {
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        for e in rd.flatten() {
            let path = e.path().join(file);
            if !path.is_file() {
                continue;
            }
            let uid = e.file_name().to_string_lossy().to_string();
            let text = if file == "cache.db" {
                read_eds_cache(&path)
            } else {
                read_source_file(&path, MAX_SOURCE_BYTES, "an Evolution calendar file")
            };
            if let Some(text) = text.filter(|t| t.contains("BEGIN:VEVENT")) {
                let name = eds_name(&uid).or_else(|| (uid == "system").then(|| "Personnel".to_string()));
                out.push(Source { name, text });
            }
        }
    }
    out
}

/// A fetched address is fetched again once this old.
const URL_FRESH_FOR: Duration = Duration::from_secs(600);
/// Longest wait for addresses being fetched while answering `calendar_events` (the core gives the
/// whole request 10 s); past it the last copy of each address is used, and the fetch goes on.
const URL_WAIT: Duration = Duration::from_secs(4);
/// Timeout of one fetch, in the background.
const URL_TIMEOUT: Duration = Duration::from_secs(20);

/// Delay before fetching an address again after `failures` failures in a row: 1, 5, then 15 min.
fn url_backoff(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 | 1 => 60,
        2 => 300,
        _ => 900,
    })
}

/// What is known of one `.ics` address.
#[derive(Default)]
struct UrlEntry {
    /// Last copy fetched, even old.
    text: Option<String>,
    /// When `text` was fetched.
    fetched_at: Option<Instant>,
    /// Failures in a row since the last success.
    failures: u32,
    /// Not fetched again before this time (after a failure).
    retry_at: Option<Instant>,
    /// A fetch is under way.
    in_flight: bool,
}

impl UrlEntry {
    /// Pure decision (tested): fetch the address now?
    fn due(&self, now: Instant) -> bool {
        !self.in_flight
            && self.fetched_at.is_none_or(|at| now.saturating_duration_since(at) >= URL_FRESH_FOR)
            && self.retry_at.is_none_or(|r| now >= r)
    }

    fn finish(&mut self, text: Option<String>, now: Instant) {
        self.in_flight = false;
        match text {
            Some(t) => {
                self.text = Some(t);
                self.fetched_at = Some(now);
                self.failures = 0;
                self.retry_at = None;
            }
            None => {
                self.failures = self.failures.saturating_add(1);
                self.retry_at = Some(now + url_backoff(self.failures));
            }
        }
    }
}

type FetchFn = dyn Fn(&str) -> Option<String> + Send + Sync;
type ClockFn = dyn Fn() -> Instant + Send + Sync;

struct UrlCacheInner {
    entries: Mutex<std::collections::HashMap<String, UrlEntry>>,
    changed: std::sync::Condvar,
    fetch: Box<FetchFn>,
    clock: Box<ClockFn>,
}

/// The `.ics` addresses of `calendars.txt`: answered from the last copy of each, fetched again in
/// a background thread, one address at a time, when stale (10 min) and not in a failure's backoff.
/// An unreachable address never holds a calendar request longer than [`URL_WAIT`].
struct UrlCache(std::sync::Arc<UrlCacheInner>);

impl UrlCache {
    fn new(fetch: Box<FetchFn>, clock: Box<ClockFn>) -> UrlCache {
        UrlCache(std::sync::Arc::new(UrlCacheInner { entries: Mutex::default(), changed: std::sync::Condvar::new(), fetch, clock }))
    }

    /// The last copy of each of `urls` (`None` when never fetched), after starting the fetches that
    /// are due and waiting at most `wait` for those under way.
    fn texts(&self, urls: &[String], wait: Duration) -> Vec<Option<String>> {
        let inner = &self.0;
        let mut entries = inner.entries.lock().unwrap_or_else(|e| e.into_inner());
        let now = (inner.clock)();
        let mut due = vec![];
        for url in urls {
            let entry = entries.entry(url.clone()).or_default();
            if entry.due(now) {
                entry.in_flight = true;
                due.push(url.clone());
            }
        }
        if !due.is_empty() {
            let worker = std::sync::Arc::clone(inner);
            let queue = due.clone();
            let spawned = std::thread::Builder::new().name("steno.calendar".into()).spawn(move || {
                for url in queue {
                    let text = (worker.fetch)(&url);
                    let mut entries = worker.entries.lock().unwrap_or_else(|e| e.into_inner());
                    entries.entry(url).or_default().finish(text, (worker.clock)());
                    worker.changed.notify_all();
                }
            });
            if spawned.is_err() {
                // No thread: the addresses stay as they were, tried again at the next request.
                for url in &due {
                    if let Some(e) = entries.get_mut(url) {
                        e.in_flight = false;
                    }
                }
            }
        }
        let deadline = Instant::now() + wait;
        loop {
            let pending = urls.iter().any(|u| entries.get(u).is_some_and(|e| e.in_flight));
            let left = deadline.saturating_duration_since(Instant::now());
            if !pending || left.is_zero() {
                break;
            }
            entries = inner.changed.wait_timeout(entries, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        urls.iter().map(|u| entries.get(u).and_then(|e| e.text.clone())).collect()
    }
}

/// The client of [`fetch_url`]: proxy from the environment, bounded request, and HTTPS only on
/// every hop, so a redirect to `http://` is refused before anything is sent in clear.
fn url_agent() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().https_only(true).try_proxy_from_env(true).timeout(URL_TIMEOUT)
}

/// One fetch of an address (run in the background by [`UrlCache`]).
fn fetch_url(url: &str) -> Option<String> {
    let response = url_agent().build().get(url).call().map_err(|e| {
        if e.kind() == ureq::ErrorKind::InsecureRequestHttpsOnly {
            steno_audio_common::log::warn("calendar: a .ics address of calendars.txt redirects to http://, refused");
        }
    });
    let body = response.ok().and_then(|r| match read_bounded_text(r.into_reader(), MAX_SOURCE_BYTES) {
        Ok(text) => Some(text),
        Err(why) => {
            warn_source("a .ics address of calendars.txt", why, MAX_SOURCE_BYTES);
            None
        }
    });
    if body.is_none() {
        steno_audio_common::log::warn("calendrier : adresse .ics injoignable");
    }
    body
}

static URLS: std::sync::LazyLock<UrlCache> = std::sync::LazyLock::new(|| UrlCache::new(Box::new(fetch_url), Box::new(Instant::now)));

fn calname(text: &str) -> Option<String> {
    ical::unfold(text)
        .iter()
        .find_map(|l| l.strip_prefix("X-WR-CALNAME:").map(|v| ical::unescape(v).trim().to_string()))
        .filter(|v| !v.is_empty())
}

/// Where a `calendars.txt` entry is read from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EntrySource {
    /// Address fetched over HTTPS.
    Url(String),
    /// Local `.ics` file.
    File(PathBuf),
    /// Plain `http://` address, refused: its secret and the agenda would travel unencrypted.
    /// Only the host is kept, the rest of the address may be the secret.
    Insecure { host: String },
}

/// `rest` when `entry` starts with `scheme` (any letter case).
fn strip_scheme<'a>(entry: &'a str, scheme: &str) -> Option<&'a str> {
    let head = entry.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme).then(|| &entry[scheme.len()..])
}

/// Host of an address without its scheme (no user info, path, query or fragment).
fn host_of(rest: &str) -> String {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default().to_string()
}

/// Pure decision (tested): `https://` is fetched as is, `webcal://` over HTTPS, `http://` is
/// refused, anything else is a file path (`~/` = the home folder).
pub(crate) fn entry_source(entry: &str, home: &Path) -> EntrySource {
    if let Some(rest) = strip_scheme(entry, "https://") {
        EntrySource::Url(format!("https://{rest}"))
    } else if let Some(rest) = strip_scheme(entry, "webcal://") {
        EntrySource::Url(format!("https://{rest}"))
    } else if let Some(rest) = strip_scheme(entry, "http://") {
        EntrySource::Insecure { host: host_of(rest) }
    } else {
        EntrySource::File(entry.strip_prefix("~/").map(|r| home.join(r)).unwrap_or_else(|| PathBuf::from(entry)))
    }
}

/// Warns about refused `http://` entries at most once an hour per host (the calendar is read
/// on every planning refresh).
fn warn_insecure(host: &str) {
    static WARNED: std::sync::LazyLock<steno_audio_common::log::RateLimiter> =
        std::sync::LazyLock::new(|| steno_audio_common::log::RateLimiter::new(3600));
    if WARNED.allow(host) {
        steno_audio_common::log::warn(&format!(
            "calendar: ignoring the http:// address for host {host} in calendars.txt: secret calendar addresses are only fetched over https:// (replace http:// with https://)"
        ));
    }
}

fn user_sources() -> Vec<Source> {
    let home = home();
    let entries: Vec<EntrySource> = user_entries().iter().map(|e| entry_source(e, &home)).collect();
    let urls: Vec<String> = entries.iter().filter_map(|e| if let EntrySource::Url(u) = e { Some(u.clone()) } else { None }).collect();
    let mut fetched = URLS.texts(&urls, URL_WAIT).into_iter();
    entries
        .into_iter()
        .filter_map(|e| {
            let text = match e {
                EntrySource::Url(_) => fetched.next().flatten()?,
                EntrySource::File(p) => read_source_file(&p, MAX_SOURCE_BYTES, "a .ics file of calendars.txt")?,
                EntrySource::Insecure { host } => {
                    warn_insecure(&host);
                    return None;
                }
            };
            Some(Source { name: calname(&text), text })
        })
        .collect()
}

fn sources_available() -> bool {
    let home = home();
    if user_entries().iter().any(|e| !matches!(entry_source(e, &home), EntrySource::Insecure { .. })) {
        return true;
    }
    [(cache_dir().join("evolution/calendar"), "cache.db"), (data_dir().join("evolution/calendar"), "calendar.ics")]
        .iter()
        .any(|(base, f)| std::fs::read_dir(base).map(|rd| rd.flatten().any(|e| e.path().join(f).is_file())).unwrap_or(false))
}

/// `granted` dès qu'une source de calendrier existe (pas d'autorisation à accorder sous Linux).
pub(crate) fn status() -> PermissionValue {
    if sources_available() { PermissionValue::Granted } else { PermissionValue::Unknown }
}

/// Mise en forme pure (testée) : occurrences triées, hors journées entières, sans doublon, 200 au plus.
pub(crate) fn to_events(mut occ: Vec<(Option<String>, ical::Occurrence)>, me: &[String]) -> Vec<CalendarEvent> {
    occ.retain(|(_, o)| !o.all_day);
    occ.sort_by_key(|(_, o)| o.start.timestamp());
    // Même réunion vue par deux sources (compte en ligne et .ics) : une seule fois.
    let mut seen: Vec<(String, jiff::Timestamp)> = vec![];
    let mut out = vec![];
    for (cal, o) in occ {
        let key = (if o.uid.is_empty() { o.summary.clone() } else { o.uid.clone() }, o.start.timestamp());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let id = if o.uid.is_empty() {
            format!("{}-{}", o.summary, o.start.timestamp().as_second())
        } else {
            format!("{}-{}", o.uid, o.start.timestamp().as_second())
        };
        out.push(CalendarEvent {
            id,
            title: o.summary.clone(),
            start: iso8601(&o.start),
            end: iso8601(&o.end),
            all_day: false,
            location: o.location.clone(),
            url: o.url.clone(),
            notes: o.description.clone(),
            calendar: cal,
            series: (o.recurring && !o.uid.is_empty()).then(|| o.uid.clone()),
            attendees: o
                .attendees
                .iter()
                .map(|a| CalendarAttendee {
                    name: a.name.clone(),
                    email: a.email.clone(),
                    status: a.status.clone(),
                    organizer: a.organizer,
                    me: a.email.as_ref().map(|e| me.contains(&e.to_lowercase())).unwrap_or(false),
                })
                .collect(),
        });
        if out.len() >= 200 {
            break;
        }
    }
    out
}

/// Événements entre `from` et `to` (hors journées entières), triés par début.
pub(crate) fn events(from: &ZonedDateTime, to: &ZonedDateTime) -> Vec<CalendarEvent> {
    let mut occ = vec![];
    for s in eds_sources().into_iter().chain(user_sources()) {
        let comps = ical::vevents(&s.text);
        occ.extend(ical::expand(&comps, from, to).into_iter().map(|o| (s.name.clone(), o)));
    }
    to_events(occ, &my_emails())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fichiers_de_configuration() {
        assert_eq!(
            source_display_name("[Data Source]\nDisplayName=Travail\nEnabled=true\n[Calendar]\nColor=#fff\n"),
            Some("Travail".into())
        );
        assert_eq!(
            goa_emails("[Account account_1]\nProvider=google\nIdentity=Moi@Exemple.fr\nPresentationIdentity=moi@exemple.fr\n"),
            vec!["moi@exemple.fr", "moi@exemple.fr"]
        );
        assert_eq!(calname("BEGIN:VCALENDAR\r\nX-WR-CALNAME:Équipe\r\n"), Some("Équipe".into()));
    }

    #[test]
    fn calendar_addresses_are_only_fetched_over_https() {
        let home = Path::new("/home/someone");
        let url = |u: &str| EntrySource::Url(u.into());
        assert_eq!(
            entry_source("https://calendar.example.org/private-1a2b3c/basic.ics", home),
            url("https://calendar.example.org/private-1a2b3c/basic.ics")
        );
        assert_eq!(entry_source("webcal://calendar.example.org/team.ics", home), url("https://calendar.example.org/team.ics"));
        assert_eq!(entry_source("WEBCAL://calendar.example.org/team.ics", home), url("https://calendar.example.org/team.ics"));
        // Plain http is refused, and only the host is kept (never the secret path or user info).
        assert_eq!(
            entry_source("http://calendar.example.org/private-1a2b3c/basic.ics", home),
            EntrySource::Insecure { host: "calendar.example.org".into() }
        );
        assert_eq!(
            entry_source("HTTP://user:s3cret@calendar.example.org:8080?token=abc", home),
            EntrySource::Insecure { host: "calendar.example.org:8080".into() }
        );
        assert_eq!(entry_source("~/agendas/team.ics", home), EntrySource::File("/home/someone/agendas/team.ics".into()));
        assert_eq!(entry_source("/srv/agendas/team.ics", home), EntrySource::File("/srv/agendas/team.ics".into()));
    }

    #[test]
    fn calendar_sources_are_read_with_a_bound() {
        assert_eq!(read_bounded_text(&b"BEGIN:VCALENDAR"[..], 15), Ok("BEGIN:VCALENDAR".into()));
        assert_eq!(read_bounded_text(&b"BEGIN:VCALENDAR"[..], 14), Err("too large"));
        assert_eq!(read_bounded_text(&b"BEGIN:\xff"[..], 100), Err("not UTF-8"));
        // Only the bound and one byte are read, whatever the source holds.
        let mut endless = std::io::repeat(b'x');
        assert_eq!(read_bounded_text(&mut endless, 1024), Err("too large"));

        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("team.ics");
        assert_eq!(read_source_file(&path, 10, "test"), None, "no file");
        std::fs::write(&path, "0123456789").unwrap();
        assert_eq!(read_source_file(&path, 10, "test").as_deref(), Some("0123456789"));
        assert_eq!(read_source_file(&path, 9, "test"), None);
    }

    /// A [`UrlCache`] whose fetch answers from `answers` (one per call, `None` = failure, then
    /// failures), sleeping `delay` first, on a clock the test moves; plus the number of fetches.
    fn url_cache(
        answers: Vec<Option<&str>>,
        delay: Duration,
    ) -> (UrlCache, std::sync::Arc<std::sync::atomic::AtomicUsize>, std::sync::Arc<Mutex<Instant>>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let now = std::sync::Arc::new(Mutex::new(Instant::now()));
        let answers: Vec<Option<String>> = answers.into_iter().map(|a| a.map(String::from)).collect();
        let counter = std::sync::Arc::clone(&calls);
        let fetch = move |_: &str| {
            std::thread::sleep(delay);
            answers.get(counter.fetch_add(1, Ordering::SeqCst)).cloned().flatten()
        };
        let clock = std::sync::Arc::clone(&now);
        let cache = UrlCache::new(Box::new(fetch), Box::new(move || *clock.lock().unwrap()));
        (cache, calls, now)
    }

    #[test]
    fn a_failed_address_is_retried_after_a_backoff_and_its_last_copy_kept() {
        use std::sync::atomic::Ordering;
        let urls = vec!["https://agenda.exemple.fr/equipe.ics".to_string()];
        let wait = Duration::from_secs(5);
        let (cache, calls, now) = url_cache(vec![None, Some("v1"), None, Some("v2")], Duration::ZERO);
        let advance = |d: Duration| *now.lock().unwrap() += d;

        // First fetch fails: nothing to show, not tried again before 1 min.
        assert_eq!(cache.texts(&urls, wait), vec![None]);
        advance(Duration::from_secs(30));
        assert_eq!(cache.texts(&urls, wait), vec![None]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // After the backoff it answers, and that copy is used for 10 min without fetching.
        advance(Duration::from_secs(31));
        assert_eq!(cache.texts(&urls, wait), vec![Some("v1".into())]);
        advance(Duration::from_secs(599));
        assert_eq!(cache.texts(&urls, wait), vec![Some("v1".into())]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // Stale: fetched again; a failure keeps the last copy, the next try comes 1 min later.
        advance(Duration::from_secs(1));
        assert_eq!(cache.texts(&urls, wait), vec![Some("v1".into())]);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        advance(Duration::from_secs(60));
        assert_eq!(cache.texts(&urls, wait), vec![Some("v2".into())]);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn failures_in_a_row_back_off_longer() {
        assert_eq!(url_backoff(1), Duration::from_secs(60));
        assert_eq!(url_backoff(2), Duration::from_secs(300));
        assert_eq!(url_backoff(3), Duration::from_secs(900));
        assert_eq!(url_backoff(40), Duration::from_secs(900));
    }

    #[test]
    fn an_unreachable_address_does_not_hold_the_calendar_request() {
        use std::sync::atomic::Ordering;
        let urls = vec!["https://10.255.255.1/equipe.ics".to_string()];
        let (cache, calls, _now) = url_cache(vec![Some("v1")], Duration::from_secs(1));
        let started = Instant::now();
        assert_eq!(cache.texts(&urls, Duration::from_millis(100)), vec![None]);
        assert!(started.elapsed() < Duration::from_millis(800), "the request waited for the slow fetch");
        // A request during the fetch does not start a second one; once done, its copy is used.
        assert_eq!(cache.texts(&urls, Duration::ZERO), vec![None]);
        assert_eq!(cache.texts(&urls, Duration::from_secs(10)), vec![Some("v1".into())]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// ureq checks `https_only` on each hop, redirects included: refusing a plain request is what
    /// keeps a redirect from `https://` from going out in clear.
    #[test]
    fn the_calendar_client_never_sends_a_plain_http_request() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/private-1a2b3c/basic.ics", listener.local_addr().unwrap());
        let agent = url_agent().try_proxy_from_env(false).build();
        let error = agent.get(&url).call().expect_err("plain http is refused");
        assert_eq!(error.kind(), ureq::ErrorKind::InsecureRequestHttpsOnly, "{error}");
        assert!(listener.accept().is_err(), "nothing may reach the server");
    }

    #[test]
    fn calendar_list_keeps_its_first_entries() {
        assert_eq!(
            list_entries("# mes agendas\n\n  ~/agendas/team.ics  \r\nhttps://calendar.example.org/a.ics\n"),
            ["~/agendas/team.ics", "https://calendar.example.org/a.ics"]
        );
        let many: String = (0..MAX_LIST_ENTRIES + 5).map(|i| format!("/srv/agendas/{i}.ics\n")).collect();
        let kept = list_entries(&many);
        assert_eq!(kept.len(), MAX_LIST_ENTRIES);
        assert_eq!(kept[0], "/srv/agendas/0.ics");
    }

    #[test]
    fn mise_en_forme() {
        let t = |s: &str| s.parse::<jiff::Timestamp>().unwrap().to_zoned_datetime(jiff::tz::TimeZone::system());
        let occ = |uid: &str, start: &str, all_day: bool| ical::Occurrence {
            uid: uid.into(),
            summary: uid.into(),
            start: t(start),
            end: t(start).checked_add(jiff::SignedDuration::from_mins(30)).unwrap(),
            all_day,
            location: None,
            url: None,
            description: None,
            attendees: vec![ical::Attendee {
                name: Some("Moi".into()),
                email: Some("MOI@exemple.fr".into()),
                status: "accepted".into(),
                organizer: false,
            }],
            recurring: uid == "b",
        };
        let v = vec![
            (Some("B".into()), occ("b", "2026-11-27T11:00:00+01:00", false)),
            (Some("A".into()), occ("a", "2026-11-27T09:00:00+01:00", false)),
            (None, occ("a", "2026-11-27T09:00:00+01:00", false)),
            (None, occ("conge", "2026-11-27T00:00:00+01:00", true)),
        ];
        let e = to_events(v, &["moi@exemple.fr".into()]);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].title, "a");
        assert_eq!(e[0].calendar.as_deref(), Some("A"));
        assert!(e[0].attendees[0].me);
        // The series of a recurring event is its UID; a one-off event has none.
        assert_eq!((e[0].series.as_deref(), e[1].series.as_deref()), (None, Some("b")));
    }
}
