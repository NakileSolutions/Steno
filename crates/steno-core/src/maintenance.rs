//! Maintenance périodique : battement de cœur, sauvegarde quotidienne, rétention.

use crate::core::Inner;
use crate::db::{Db, process_gone};
use crate::events::CoreEvent;
use crate::live::LiveCmd;
use crate::model::JobKind;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub(crate) fn spawn(inner: Arc<Inner>) {
    // Battement de cœur (la CLI sait ainsi que l'app traite la file de tâches). A single
    // process owns it: see `Db::beat_heartbeat`.
    let i = inner.clone();
    inner.tasks.spawn(async move {
        let pid = std::process::id();
        // Last other process seen holding the heartbeat. Once this one owns it and that process
        // is gone, the meeting it left `live` is closed. A stale heartbeat is not enough: a
        // stalled process, or one just out of sleep, may still be recording.
        let mut other = None;
        loop {
            match i.db.other_heartbeat_owner() {
                Ok(Some(owner)) => other = Some(owner),
                Ok(None) => {
                    // Ours, or released by a clean shutdown, which ends its own meeting.
                    if !i.owns_heartbeat.load(Ordering::SeqCst) {
                        other = None;
                    }
                }
                Err(e) => tracing::warn!("heartbeat: {e:#}"),
            }
            match i.db.beat_heartbeat(pid) {
                Ok(owner) => i.set_heartbeat_owner(owner),
                // The ownership stays as it was; the next beat retries.
                Err(e) => tracing::warn!("heartbeat: {e:#}"),
            }
            if i.owns_heartbeat.load(Ordering::SeqCst) && other.as_deref().is_some_and(process_gone) {
                other = None;
                i.send_live(LiveCmd::CloseStale);
            }
            if let Err(e) = i.reload_settings_if_changed() {
                tracing::warn!("settings reload: {e:#}");
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = i.shutdown.cancelled() => {
                    let _ = i.db.release_heartbeat(pid);
                    break;
                }
            }
        }
    });
    let tasks = inner.tasks.clone();
    tasks.spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(20)) => {}
            _ = inner.shutdown.cancelled() => return,
        }
        loop {
            off_the_runtime(&inner, |i| {
                for (step, e) in run_once(i) {
                    tracing::warn!("maintenance: {step}: {e:#}");
                }
            })
            .await;
            // Until the next pass, backups outdated by a deletion are replaced within a minute.
            let next = tokio::time::Instant::now() + Duration::from_secs(6 * 3600);
            while tokio::time::Instant::now() < next {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    _ = inner.shutdown.cancelled() => return,
                }
                off_the_runtime(&inner, |i| {
                    if let Err(e) = refresh_backups_if_outdated(i) {
                        tracing::warn!("backups: {e:#}");
                    }
                })
                .await;
            }
        }
    });
}

/// Runs blocking work (backups, purges, file removals) on a thread of its own, so that no async
/// worker is held for as long as it takes.
async fn off_the_runtime(inner: &Arc<Inner>, work: fn(&Inner)) {
    let i = inner.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || work(&i)).await {
        tracing::error!("maintenance interrupted: {e}");
    }
}

/// Daily backups kept: at most this many, none older than this many days (fewer with a shorter
/// transcript retention).
const DAILY_BACKUPS: u32 = 7;
/// Backups taken before a migration (`avant-migration-v{N}-{timestamp}.db`) kept.
const MIGRATION_BACKUPS: usize = 2;
/// `runtime` key set when a deletion left data in the backups that the live database no longer
/// has (value: a fresh id, so that a deletion made during the refresh is not forgotten).
const BACKUPS_OUTDATED: &str = "backups_outdated";
/// `runtime` key holding the last failed backup ([`BackupFailure`] as JSON), deleted once a
/// backup is written again.
const BACKUP_FAILURE: &str = "backup_failure";

/// Backups failing since `since` (a full disk, a `backups/` folder that is not writable…),
/// shown by `steno doctor` and notified once a day.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct BackupFailure {
    /// First failure in a row (ISO 8601).
    pub since: String,
    /// Cause of the last failure.
    pub error: String,
    /// Day (`YYYY-MM-DD`) of the last notification.
    #[serde(default)]
    notified: Option<String>,
}

/// The backups failing since the last one written, if any (an unreadable value counts as none).
pub(crate) fn backup_failure(db: &Db) -> Result<Option<BackupFailure>> {
    Ok(db.get_runtime(BACKUP_FAILURE)?.and_then(|(v, _)| serde_json::from_str(&v).ok()))
}

/// Remembers a failed backup and notifies it, at most once a day: a full disk does not go
/// unnoticed.
fn record_backup_failure(inner: &Inner, error: &anyhow::Error) -> Result<()> {
    let today = jiff::ZonedDateTime::now().date().strftime("%Y-%m-%d").to_string();
    let previous = backup_failure(&inner.db)?;
    let notify = previous.as_ref().and_then(|p| p.notified.as_deref()) != Some(today.as_str());
    let failure = BackupFailure {
        since: previous.as_ref().map_or_else(crate::now_iso, |p| p.since.clone()),
        error: format!("{error:#}"),
        notified: if notify { Some(today) } else { previous.and_then(|p| p.notified) },
    };
    // Saved before notifying: a failure every minute (backup refresh) is notified only once.
    inner.db.set_runtime(BACKUP_FAILURE, &serde_json::to_string(&failure)?)?;
    if notify {
        inner.emit(CoreEvent::Notify {
            title: inner.tr("Sauvegarde de Sténo impossible", "Sténo could not back up its data"),
            body: inner.tr(
                "La sauvegarde quotidienne de la base échoue (disque plein ?). Lancez « steno doctor » pour en voir la cause.",
                "The daily backup of the database is failing (disk full?). Run “steno doctor” to see why.",
            ),
            route: None,
        });
    }
    Ok(())
}

/// Creates the backups folder and writes a backup to `dest` there, remembering the outcome
/// ([`backup_failure`]).
fn take_backup(inner: &Inner, dir: &Path, dest: &Path) -> Result<()> {
    let written = crate::paths::create_private_dir(dir).map_err(anyhow::Error::from).and_then(|()| write_backup(inner, dest));
    let recorded = match &written {
        Ok(()) => inner.db.delete_runtime(BACKUP_FAILURE),
        Err(e) => record_backup_failure(inner, e),
    };
    if let Err(e) = recorded {
        tracing::warn!("backup outcome not recorded: {e:#}");
    }
    written
}

/// Today's backup (`VACUUM INTO`), if not taken yet.
pub(crate) fn daily_backup(inner: &Inner) -> Result<()> {
    let _writing = inner.backups.lock().unwrap_or_else(|e| e.into_inner());
    if inner.db.path().is_none() {
        return Ok(());
    }
    let dir = crate::paths::backups_dir();
    let dest = dir.join(daily_backup_name(jiff::ZonedDateTime::now().date()));
    if dest.exists() {
        return Ok(());
    }
    take_backup(inner, &dir, &dest)
}

/// Prunes the backups: the last [`DAILY_BACKUPS`] days at most, none older than the transcript
/// retention, and the last [`MIGRATION_BACKUPS`] pre-migration copies (none older than the
/// retention either). Run before today's backup, so that it frees space first.
fn prune_old_backups(inner: &Inner) -> Result<()> {
    let dir = crate::paths::backups_dir();
    if inner.db.path().is_none() || !dir.is_dir() {
        return Ok(());
    }
    let retention = inner.settings().privacy.transcript_retention_days.filter(|d| *d > 0);
    prune_backups(&dir, jiff::ZonedDateTime::now().date(), retention)
}

fn daily_backup_name(day: jiff::civil::Date) -> String {
    format!("steno-{}.db", day.strftime("%Y-%m-%d"))
}

/// A consistent copy of the database, readable by the user only, that replaces `dest` only once
/// complete.
fn write_backup(inner: &Inner, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("db.tmp");
    let written = inner.db.backup_to(&tmp).and_then(|()| {
        restrict_to_owner(&tmp);
        Ok(std::fs::rename(&tmp, dest)?)
    });
    if written.is_err() {
        // A partial copy (full disk) would keep taking the space.
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Mode 0600 on Unix (a backup holds the whole database).
fn restrict_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Removes the backups that are too many or too old (see [`prune_old_backups`]). Files whose name
/// carries no readable date are left alone.
fn prune_backups(dir: &Path, today: jiff::civil::Date, retention_days: Option<u32>) -> Result<()> {
    let days_before = |days: u32| jiff::Span::new().try_days(days).ok().and_then(|span| today.checked_sub(span).ok());
    let mut daily = Vec::new();
    let mut migration = Vec::new();
    for path in std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".db")) else { continue };
        if let Some(day) = name.strip_prefix("steno-").and_then(|d| jiff::civil::Date::strptime("%Y-%m-%d", d).ok()) {
            daily.push((day, path));
        } else if let Some(at) = name
            .strip_prefix("avant-migration-")
            .and_then(|n| n.split_once('-'))
            .and_then(|(_, at)| jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", at).ok())
        {
            migration.push((at, path));
        }
    }
    // Most recent first.
    daily.sort_by_key(|b| std::cmp::Reverse(b.0));
    migration.sort_by_key(|b| std::cmp::Reverse(b.0));
    let daily_cutoff = days_before(retention_days.map_or(DAILY_BACKUPS, |r| r.min(DAILY_BACKUPS)));
    for (i, (day, path)) in daily.iter().enumerate() {
        if i >= DAILY_BACKUPS as usize || daily_cutoff.is_some_and(|c| *day <= c) {
            let _ = std::fs::remove_file(path);
        }
    }
    let migration_cutoff = retention_days.and_then(days_before);
    for (i, (at, path)) in migration.iter().enumerate() {
        if i >= MIGRATION_BACKUPS || migration_cutoff.is_some_and(|c| at.date() <= c) {
            let _ = std::fs::remove_file(path);
        } else {
            // Copies made by earlier versions kept the default mode.
            restrict_to_owner(path);
        }
    }
    Ok(())
}

/// Marks the backups as holding data deleted since they were taken (a meeting, a project's
/// meetings, transcripts past their retention): the maintenance task replaces them within a
/// minute, or at the next start, with [`refresh_backups_if_outdated`].
pub(crate) fn backups_outdated(db: &Db) {
    if let Err(e) = db.set_runtime(BACKUPS_OUTDATED, &uuid::Uuid::new_v4().to_string()) {
        tracing::warn!("backups could not be marked outdated: {e:#}");
    }
}

/// If a deletion outdated the backups: takes today's backup again and deletes every other one,
/// pre-migration copies included, so that no backup keeps what the user or the retention
/// deleted.
pub(crate) fn refresh_backups_if_outdated(inner: &Inner) -> Result<()> {
    let _writing = inner.backups.lock().unwrap_or_else(|e| e.into_inner());
    let Some((mark, _)) = inner.db.get_runtime(BACKUPS_OUTDATED)? else { return Ok(()) };
    if inner.db.path().is_some() {
        let dir = crate::paths::backups_dir();
        let today = dir.join(daily_backup_name(jiff::ZonedDateTime::now().date()));
        take_backup(inner, &dir, &today)?;
        for path in std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()) {
            let backup = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| (n.starts_with("steno-") || n.starts_with("avant-migration-")) && n.ends_with(".db"));
            if backup && path != today {
                std::fs::remove_file(&path)?;
            }
        }
    }
    inner.db.clear_runtime_if(BACKUPS_OUTDATED, &mark)
}

/// One maintenance pass: transcript retention, backups, audio cleanup. Each step runs whatever
/// happened to the others (a full disk failing the backup must not keep transcripts past
/// their retention, nor the recordings whose deletion would free space). Returns the failed
/// steps with their cause.
pub(crate) fn run_once(inner: &Inner) -> Vec<(String, anyhow::Error)> {
    let mut failures = vec![];
    let mut purged = 0;
    match purge_expired_transcripts(inner) {
        Ok(n) => purged += n,
        Err(e) => failures.push(("transcript retention".to_string(), e)),
    }
    // Projects with a shorter transcript retention (never longer than the settings'), each on
    // its own.
    match inner.db.project_retentions() {
        Ok(projects) => {
            for (project, days) in projects {
                match purge_expired_project_transcripts(inner, project, days) {
                    Ok(n) => purged += n,
                    Err(e) => failures.push((format!("retention of project {project}"), e)),
                }
            }
        }
        Err(e) => failures.push(("project retention".to_string(), e)),
    }
    // Backups after the purge: none keeps the transcripts it just deleted. Old backups are
    // pruned before today's is taken, so that a nearly full disk gets their space back first.
    if purged > 0 {
        backups_outdated(&inner.db);
    }
    type Step = fn(&Inner) -> Result<()>;
    let steps: [(&str, Step); 5] = [
        ("backup refresh", refresh_backups_if_outdated),
        ("backup pruning", prune_old_backups),
        ("daily backup", daily_backup),
        // Before the cleanup: an audio still to keep is encoded while its recording is there.
        ("kept audio", crate::meeting_audio::maintain),
        ("audio cleanup", clean_audio),
    ];
    for (step, run) in steps {
        if let Err(e) = run(inner) {
            failures.push((step.to_string(), e));
        }
    }
    failures
}

/// Deletes the transcript sentences older than the settings' retention; returns how many.
fn purge_expired_transcripts(inner: &Inner) -> Result<usize> {
    let Some(days) = inner.settings().privacy.transcript_retention_days.filter(|d| *d > 0) else { return Ok(0) };
    let age = jiff::SignedDuration::try_from_hours(i64::from(days) * 24);
    // A retention reaching past the oldest representable date has nothing to purge.
    let Some(cutoff) = age.and_then(|age| jiff::ZonedDateTime::now().checked_sub(age).ok()) else { return Ok(0) };
    // Compared as an instant with `meetings.started_at`, whatever offset each was written with.
    let before = steno_protocol::iso8601(&cutoff);
    let n = inner.db.purge_transcripts_before(&before)?;
    forget_kept_audio(inner, &before, None)?;
    if n > 0 {
        tracing::info!("retention: {n} transcript sentences deleted");
    }
    Ok(n)
}

/// Deletes the project's transcript sentences older than its own retention; returns how many.
fn purge_expired_project_transcripts(inner: &Inner, project: i64, days: i64) -> Result<usize> {
    let age = jiff::SignedDuration::try_from_hours(days.saturating_mul(24));
    let Some(cutoff) = age.and_then(|age| jiff::ZonedDateTime::now().checked_sub(age).ok()) else { return Ok(0) };
    let before = steno_protocol::iso8601(&cutoff);
    let n = inner.db.purge_project_transcripts_before(project, &before)?;
    forget_kept_audio(inner, &before, Some(project))?;
    if n > 0 {
        tracing::info!("retention of project {project}: {n} transcript sentences deleted");
    }
    Ok(n)
}

/// The kept audio (D-004) follows the transcript retention: the meetings started before `before`
/// (of `project` only, when given) lose it.
fn forget_kept_audio(inner: &Inner, before: &str, project: Option<i64>) -> Result<()> {
    for id in inner.db.forget_meeting_audio_before(before, project)? {
        crate::meeting_audio::remove_files(&id);
        tracing::info!(meeting = id, "retention: kept audio deleted");
    }
    Ok(())
}

/// Deletes the recordings in `cache/` older than the audio retention (0 = as soon as
/// processed), except the live meeting's and those whose processing is still to come. A
/// recording that cannot be checked or deleted is logged and the others are still handled.
fn clean_audio(inner: &Inner) -> Result<()> {
    let rd = match std::fs::read_dir(crate::paths::cache_dir()) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let max_age = Duration::from_secs(inner.settings().privacy.audio_retention_days as u64 * 86400);
    let live = inner.db.live_meeting()?.map(|m| m.id);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if Some(&name) == live.as_ref() {
            continue;
        }
        match processing_pending(inner, &name) {
            Ok(false) => {}
            Ok(true) => continue,
            // Unreadable: the recording may still be needed.
            Err(err) => {
                tracing::warn!(meeting = name, "audio kept, its processing could not be checked: {err:#}");
                continue;
            }
        }
        let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
        if age >= max_age
            && let Err(err) = std::fs::remove_dir_all(e.path())
        {
            tracing::warn!(meeting = name, "old audio not deleted: {err}");
        }
    }
    Ok(())
}

/// Whether the meeting's processing is still to come: a `diarize` job (which retranscribes and
/// diarizes from the recording) or a `report` job, pending or running, or its kept audio
/// ([`crate::meeting_audio::holds_recording`]).
fn processing_pending(inner: &Inner, meeting_id: &str) -> Result<bool> {
    Ok(inner.db.has_job(JobKind::Report, meeting_id, &["pending", "running"])?
        || inner.db.has_job(JobKind::Diarize, meeting_id, &["pending", "running"])?
        || crate::meeting_audio::holds_recording(inner, meeting_id)?)
}

/// With a 0-day audio retention, deletes the meeting's recording as soon as its processing is
/// over, whatever the outcome: summary written or failed, confidential meeting ended, summary
/// cancelled by a switch to confidential. Kept while the meeting is live or its processing is
/// still to come ([`processing_pending`]); the periodic maintenance above stays the safety net.
pub(crate) fn release_audio_if_done(inner: &Inner, meeting_id: &str) -> Result<()> {
    if inner.settings().privacy.audio_retention_days != 0 {
        return Ok(());
    }
    let Some(dir) = crate::paths::meeting_subdir(&crate::paths::cache_dir(), meeting_id) else { return Ok(()) };
    if !dir.exists() {
        return Ok(());
    }
    let live = inner.db.get_meeting(meeting_id)?.is_some_and(|m| m.status == "live");
    if live || processing_pending(inner, meeting_id)? {
        return Ok(());
    }
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => tracing::info!(meeting = meeting_id, "audio deleted after processing"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(meeting = meeting_id, "audio not deleted after processing: {e}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Core;
    use crate::db::NewSegment;
    use crate::model::Meeting;

    /// A core on a database file, with an empty backups folder (this test thread's own).
    fn core_with_file(dir: &tempfile::TempDir) -> Core {
        let core = Core::new(Db::open(&dir.path().join("steno.db")).unwrap(), Default::default()).unwrap();
        let _ = std::fs::remove_dir_all(crate::paths::backups_dir());
        // A file in its place: left by `backup_failure_does_not_stop_retention_nor_audio_cleanup`.
        let _ = std::fs::remove_file(crate::paths::backups_dir());
        std::fs::create_dir_all(crate::paths::backups_dir()).unwrap();
        core
    }

    /// Today's backup and pruning, as a maintenance pass does them.
    fn prune_and_back_up(inner: &Inner) {
        prune_old_backups(inner).unwrap();
        daily_backup(inner).unwrap();
    }

    fn backups() -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(crate::paths::backups_dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn day(days_ago: i64) -> jiff::civil::Date {
        jiff::ZonedDateTime::now().date().checked_sub(jiff::Span::new().days(days_ago)).unwrap()
    }

    fn touch(name: &str) {
        std::fs::write(crate::paths::backups_dir().join(name), b"made-up backup").unwrap();
    }

    fn add_meeting(core: &Core, id: &str, started_at: &str, text: &str) {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some("Atelier des lutins".into()),
                title_source: Some("user".into()),
                started_at: started_at.into(),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
        core.db()
            .insert_segment(&NewSegment {
                meeting_id: id.into(),
                ts: started_at.into(),
                t0: Some(1.0),
                t1: Some(2.0),
                channel: "me".into(),
                speaker: "Moi".into(),
                text: text.into(),
                private: false,
                is_echo: false,
            })
            .unwrap();
    }

    /// Backup files (daily and pre-migration) whose bytes contain `text`.
    fn backups_holding(text: &str) -> Vec<String> {
        backups()
            .into_iter()
            .filter(|n| std::fs::read(crate::paths::backups_dir().join(n)).unwrap().windows(text.len()).any(|w| w == text.as_bytes()))
            .collect()
    }

    /// Daily backups: the last 7 days at most; pre-migration copies: the last two, by date (not
    /// by version, whose names do not sort), in mode 0600.
    #[test]
    fn daily_backup_prunes_old_and_pre_migration_backups() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        for v in ["v8-20260105-090000", "v9-20260402-101500", "v10-20260715-170000"] {
            touch(&format!("avant-migration-{v}.db"));
        }
        for n in 1..=9 {
            touch(&daily_backup_name(day(n)));
        }
        prune_and_back_up(&core.inner);
        let mut expected: Vec<String> = (0..=6).map(|n| daily_backup_name(day(n))).collect();
        expected.extend(["avant-migration-v10-20260715-170000.db".into(), "avant-migration-v9-20260402-101500.db".into()]);
        expected.sort();
        assert_eq!(backups(), expected);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in backups().into_iter().filter(|n| n.starts_with("avant-migration-") || *n == daily_backup_name(day(0))) {
                let mode = std::fs::metadata(crate::paths::backups_dir().join(&name)).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{name}");
            }
        }

        // A 3-day transcript retention: no backup older than that, of either kind.
        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(3);
        core.save_settings(s).unwrap();
        let recent = format!("avant-migration-v11-{}-080000.db", day(1).strftime("%Y%m%d"));
        touch(&recent);
        prune_and_back_up(&core.inner);
        let mut expected: Vec<String> = (0..=2).map(|n| daily_backup_name(day(n))).collect();
        expected.push(recent);
        expected.sort();
        assert_eq!(backups(), expected);
    }

    /// A backup does not wait for, nor hold, the connection that saves the transcript and the
    /// heartbeat (#883).
    #[test]
    fn backup_does_not_take_the_shared_connection() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        add_meeting(&core, "m1", "2026-11-20T10:00:00+01:00", "Les lutins rangent la forge");
        let (db, dest) = (core.db().clone(), dir.path().join("copy.db"));
        let (done, backed_up) = std::sync::mpsc::channel();
        core.db()
            .with(|_| {
                // The connection is taken for as long as this closure runs.
                std::thread::spawn(move || done.send(db.backup_to(&dest).map_err(|e| e.to_string())));
                Ok(backed_up.recv_timeout(Duration::from_secs(10)))
            })
            .unwrap()
            .expect("the backup waited for the connection")
            .unwrap();
        let copy = Db::open_read_only(&dir.path().join("copy.db")).unwrap();
        assert_eq!(copy.segments("m1", true, true).unwrap().len(), 1);
    }

    /// "Delete everything" waits for the backup being written, which still reads what it deletes.
    #[test]
    fn delete_everything_waits_for_the_backup_being_written() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        add_meeting(&core, "m1", "2026-11-20T10:00:00+01:00", "Les lutins rangent la forge");
        let writing = core.inner.backups.lock().unwrap();
        let (done, deleted) = std::sync::mpsc::channel();
        let other = core.clone();
        let thread = std::thread::spawn(move || done.send(other.delete_all_data().map_err(|e| e.to_string())));
        assert!(deleted.recv_timeout(Duration::from_millis(300)).is_err(), "did not wait");
        assert!(core.db().get_meeting("m1").unwrap().is_some());
        drop(writing);
        deleted.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        thread.join().unwrap().unwrap();
        assert!(core.db().get_meeting("m1").unwrap().is_none());
    }

    /// A deleted meeting stays in no backup once the maintenance task refreshed them: today's
    /// copy is taken again and every other one, pre-migration copies included, is deleted.
    #[test]
    fn deleted_meeting_leaves_the_backups() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        let secret = "Le dragon violet mange les cerises du jardin";
        let kept = "Les lutins rangent la forge";
        add_meeting(&core, "m-secret", "2026-11-20T10:00:00+01:00", secret);
        add_meeting(&core, "m-kept", "2026-11-21T10:00:00+01:00", kept);
        core.db().backup_to(&crate::paths::backups_dir().join(daily_backup_name(day(2)))).unwrap();
        core.db().backup_to(&crate::paths::backups_dir().join("avant-migration-v14-20261120-120000.db")).unwrap();
        prune_and_back_up(&core.inner);
        assert_eq!(backups_holding(secret).len(), 3, "every backup holds the meeting at first");

        core.delete_meeting("m-secret").unwrap();
        assert!(core.db().get_runtime(BACKUPS_OUTDATED).unwrap().is_some(), "backups marked outdated");
        refresh_backups_if_outdated(&core.inner).unwrap();
        assert_eq!(backups(), vec![daily_backup_name(day(0))]);
        assert!(backups_holding(secret).is_empty());
        assert_eq!(backups_holding(kept).len(), 1, "the rest is still backed up");
        assert!(core.db().get_runtime(BACKUPS_OUTDATED).unwrap().is_none(), "mark cleared");
    }

    /// Transcripts purged by the retention leave the backups in the same maintenance pass.
    #[test]
    fn retention_purge_leaves_the_backups() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        let old = "La licorne a perdu son parapluie orange";
        add_meeting(&core, "m-old", "2020-01-06T10:00:00+01:00", old);
        core.db().backup_to(&crate::paths::backups_dir().join(daily_backup_name(day(1)))).unwrap();
        prune_and_back_up(&core.inner);
        assert_eq!(backups_holding(old).len(), 2);

        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(30);
        core.save_settings(s).unwrap();
        let failures = run_once(&core.inner);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(backups(), vec![daily_backup_name(day(0))]);
        assert!(backups_holding(old).is_empty());
    }

    /// A backup that cannot be written (here `backups/` is a file; a full disk fails the same
    /// way) neither keeps transcripts past their retention nor old recordings: the other steps
    /// still run. The failure is remembered for `steno doctor`, notified once a day, and
    /// forgotten once a backup is written again.
    #[test]
    fn backup_failure_does_not_stop_retention_nor_audio_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_file(&dir);
        let old = "Le hibou compte les étoiles filantes";
        add_meeting(&core, "m-old", "2020-01-06T10:00:00+01:00", old);
        let audio = crate::paths::cache_dir().join("m-old");
        std::fs::create_dir_all(&audio).unwrap();
        std::fs::write(audio.join("mic.wav"), b"made-up audio").unwrap();
        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(30);
        core.save_settings(s).unwrap();
        std::fs::remove_dir_all(crate::paths::backups_dir()).unwrap();
        std::fs::write(crate::paths::backups_dir(), b"not a folder").unwrap();
        let mut events = core.subscribe();

        let failures = run_once(&core.inner);
        let steps: Vec<&str> = failures.iter().map(|(step, _)| step.as_str()).collect();
        assert!(steps.contains(&"daily backup"), "{failures:?}");
        assert!(!steps.iter().any(|s| s.contains("retention") || *s == "audio cleanup"), "{failures:?}");
        assert!(core.db().segments("m-old", true, true).unwrap().is_empty(), "transcript purged");
        assert!(!audio.exists(), "recording deleted");
        let failure = backup_failure(core.db()).unwrap().expect("backup failure remembered");
        assert!(!failure.error.is_empty());
        let mut notified = || std::iter::from_fn(|| events.try_recv().ok()).filter(|e| matches!(e, CoreEvent::Notify { .. })).count();
        assert_eq!(notified(), 1);
        let doctor = crate::doctor::backups_item(core.db()).unwrap();
        assert_eq!(doctor.status, "warn");
        assert!(doctor.message.starts_with("la sauvegarde quotidienne échoue depuis le "), "{}", doctor.message);
        assert!(doctor.message.ends_with(&failure.error), "{}", doctor.message);

        // Failing again the same day: still remembered, from the same time, not notified again.
        run_once(&core.inner);
        assert_eq!(backup_failure(core.db()).unwrap().unwrap().since, failure.since);
        assert_eq!(notified(), 0);

        std::fs::remove_file(crate::paths::backups_dir()).unwrap();
        let failures = run_once(&core.inner);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(backups(), vec![daily_backup_name(day(0))]);
        assert!(backup_failure(core.db()).unwrap().is_none(), "failure forgotten");
        assert_eq!(crate::doctor::backups_item(core.db()).unwrap().status, "ok");
    }
}
