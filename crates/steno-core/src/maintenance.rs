//! Maintenance périodique : battement de cœur, sauvegarde quotidienne, rétention.

use crate::core::Inner;
use crate::db::Db;
use anyhow::Result;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub(crate) fn spawn(inner: Arc<Inner>) {
    // Battement de cœur (la CLI sait ainsi que l'app traite la file de tâches). A single
    // process owns it: see `Db::beat_heartbeat`.
    let i = inner.clone();
    inner.tasks.spawn(async move {
        let pid = std::process::id();
        loop {
            match i.db.beat_heartbeat(pid) {
                Ok(owner) => i.set_heartbeat_owner(owner),
                // The ownership stays as it was; the next beat retries.
                Err(e) => tracing::warn!("heartbeat: {e:#}"),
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
            if let Err(e) = run_once(&inner) {
                tracing::warn!("maintenance : {e:#}");
            }
            // Until the next pass, backups outdated by a deletion are replaced within a minute.
            let next = tokio::time::Instant::now() + Duration::from_secs(6 * 3600);
            while tokio::time::Instant::now() < next {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    _ = inner.shutdown.cancelled() => return,
                }
                if let Err(e) = refresh_backups_if_outdated(&inner) {
                    tracing::warn!("backups: {e:#}");
                }
            }
        }
    });
}

/// Daily backups kept: at most this many, none older than this many days (fewer with a shorter
/// transcript retention).
const DAILY_BACKUPS: u32 = 7;
/// Backups taken before a migration (`avant-migration-v{N}-{timestamp}.db`) kept.
const MIGRATION_BACKUPS: usize = 2;
/// `runtime` key set when a deletion left data in the backups that the live database no longer
/// has (value: a fresh id, so that a deletion made during the refresh is not forgotten).
const BACKUPS_OUTDATED: &str = "backups_outdated";

/// Today's backup (`VACUUM INTO`) if not taken yet, then pruning: the last [`DAILY_BACKUPS`] days at most,
/// none older than the transcript retention, and the last [`MIGRATION_BACKUPS`] pre-migration
/// copies (none older than the retention either).
pub(crate) fn daily_backup(inner: &Inner) -> Result<()> {
    if inner.db.path().is_none() {
        return Ok(());
    }
    let dir = crate::paths::backups_dir();
    crate::paths::create_private_dir(&dir)?;
    let today = jiff::ZonedDateTime::now().date();
    let dest = dir.join(daily_backup_name(today));
    if !dest.exists() {
        write_backup(inner, &dest)?;
    }
    let retention = inner.settings().privacy.transcript_retention_days.filter(|d| *d > 0);
    prune_backups(&dir, today, retention)
}

fn daily_backup_name(day: jiff::civil::Date) -> String {
    format!("steno-{}.db", day.strftime("%Y-%m-%d"))
}

/// A consistent copy of the database, readable by the user only, that replaces `dest` only once
/// complete.
fn write_backup(inner: &Inner, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("db.tmp");
    inner.db.backup_to(&tmp)?;
    restrict_to_owner(&tmp);
    std::fs::rename(&tmp, dest)?;
    Ok(())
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

/// Removes the backups that are too many or too old (see [`daily_backup`]). Files whose name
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
    let Some((mark, _)) = inner.db.get_runtime(BACKUPS_OUTDATED)? else { return Ok(()) };
    if inner.db.path().is_some() {
        let dir = crate::paths::backups_dir();
        crate::paths::create_private_dir(&dir)?;
        let today = dir.join(daily_backup_name(jiff::ZonedDateTime::now().date()));
        write_backup(inner, &today)?;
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

pub(crate) fn run_once(inner: &Inner) -> Result<()> {
    let s = inner.settings();
    let mut purged = 0;
    if let Some(days) = s.privacy.transcript_retention_days.filter(|d| *d > 0) {
        let age = jiff::SignedDuration::try_from_hours(i64::from(days) * 24);
        // A retention reaching past the oldest representable date has nothing to purge.
        if let Some(cutoff) = age.and_then(|age| jiff::ZonedDateTime::now().checked_sub(age).ok()) {
            // Same format as `meetings.started_at`, which the purge compares as text.
            let before = steno_protocol::iso8601(&cutoff);
            let n = inner.db.purge_transcripts_before(&before)?;
            if n > 0 {
                tracing::info!("rétention : {n} phrases de transcription supprimées");
            }
            purged += n;
        }
    }
    // Projects with a shorter transcript retention (never longer than the settings').
    for (project, days) in inner.db.project_retentions()? {
        let age = jiff::SignedDuration::try_from_hours(days.saturating_mul(24));
        if let Some(cutoff) = age.and_then(|age| jiff::ZonedDateTime::now().checked_sub(age).ok()) {
            let n = inner.db.purge_project_transcripts_before(project, &steno_protocol::iso8601(&cutoff))?;
            if n > 0 {
                tracing::info!("retention of project {project}: {n} transcript sentences deleted");
            }
            purged += n;
        }
    }
    // Backups after the purge: none keeps the transcripts it just deleted. A failed backup
    // does not stop the audio cleanup below.
    if purged > 0 {
        backups_outdated(&inner.db);
    }
    if let Err(e) = refresh_backups_if_outdated(inner).and_then(|()| daily_backup(inner)) {
        tracing::warn!("backups: {e:#}");
    }
    // Audio : supprimer les tampons plus vieux que la rétention (0 = dès que traités).
    let cache = crate::paths::cache_dir();
    if let Ok(rd) = std::fs::read_dir(&cache) {
        let max_age = Duration::from_secs(s.privacy.audio_retention_days as u64 * 86400);
        let live = inner.db.live_meeting()?.map(|m| m.id);
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if Some(&name) == live.as_ref() {
                continue;
            }
            // Unreadable: the recording may still be needed.
            if processing_pending(inner, &name)? {
                continue;
            }
            let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
            if age >= max_age {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(())
}

/// Whether the meeting's processing is still to come: a `diarize` job (which retranscribes and
/// diarizes from the recording) or a `report` job, pending or running.
fn processing_pending(inner: &Inner, meeting_id: &str) -> Result<bool> {
    Ok(inner.db.has_job("report", meeting_id, &["pending", "running"])?
        || inner.db.has_job("diarize", meeting_id, &["pending", "running"])?)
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
        std::fs::create_dir_all(crate::paths::backups_dir()).unwrap();
        core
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
        daily_backup(&core.inner).unwrap();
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
        daily_backup(&core.inner).unwrap();
        let mut expected: Vec<String> = (0..=2).map(|n| daily_backup_name(day(n))).collect();
        expected.push(recent);
        expected.sort();
        assert_eq!(backups(), expected);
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
        daily_backup(&core.inner).unwrap();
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
        daily_backup(&core.inner).unwrap();
        assert_eq!(backups_holding(old).len(), 2);

        let mut s = core.settings();
        s.privacy.transcript_retention_days = Some(30);
        core.save_settings(s).unwrap();
        run_once(&core.inner).unwrap();
        assert_eq!(backups(), vec![daily_backup_name(day(0))]);
        assert!(backups_holding(old).is_empty());
    }
}
