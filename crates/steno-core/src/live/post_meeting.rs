//! After the meeting: speaker assignment, diarization and retranscription.

use super::*;
use tokio_util::sync::CancellationToken;

/// Attribue `Eux-1`, `Eux-2`… aux segments `them` selon les tours de parole.
/// Rapproche les intervenants de la diarisation hors ligne de ceux reconnus en direct : chaque
/// intervenant hors ligne reprend l'étiquette « Eux-N » du direct la plus fréquente sur ses
/// phrases (donc le nom éventuellement donné pendant la réunion) ; les autres reçoivent une
/// étiquette nouvelle.
pub(super) fn reconcile_with_live(segments: &[Segment], assigned: &[(i64, String)]) -> Vec<(i64, String)> {
    let live: HashMap<i64, &str> =
        segments.iter().filter(|s| s.channel == "them" && s.speaker.starts_with("Eux-")).map(|s| (s.id, s.speaker.as_str())).collect();
    if live.is_empty() {
        return assigned.to_vec();
    }
    // Votes : intervenant hors ligne → (étiquette du direct → nombre de phrases).
    let mut votes: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for (id, off) in assigned {
        if let Some(l) = live.get(id) {
            *votes.entry(off.as_str()).or_default().entry(l).or_default() += 1;
        }
    }
    // Attribution gloutonne, les plus gros recouvrements d'abord, une étiquette par intervenant.
    let mut pairs: Vec<(&str, &str, usize)> = votes.iter().flat_map(|(o, m)| m.iter().map(move |(l, n)| (*o, *l, *n))).collect();
    pairs.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(b.0)).then(a.1.cmp(b.1)));
    let mut map: HashMap<&str, String> = HashMap::new();
    let mut used: HashSet<&str> = HashSet::new();
    for (o, l, _) in pairs {
        if !map.contains_key(o) && !used.contains(l) {
            map.insert(o, l.to_string());
            used.insert(l);
        }
    }
    let mut next = live.values().filter_map(|l| l.trim_start_matches("Eux-").parse::<usize>().ok()).max().unwrap_or(0) + 1;
    let mut out = Vec::with_capacity(assigned.len());
    for (id, off) in assigned {
        let label = match map.get(off.as_str()) {
            Some(l) => l.clone(),
            None => {
                let l = format!("Eux-{next}");
                next += 1;
                map.insert(off.as_str(), l.clone());
                l
            }
        };
        out.push((*id, label));
    }
    out
}

/// Assigns each segment of `channel` to a diarization turn: `them` for a call, `me` for an
/// in-person meeting (asides excluded).
pub(super) fn assign_speakers_on(segments: &[Segment], turns: &[Turn], channel: &str) -> Vec<(i64, String)> {
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut out = vec![];
    for s in segments.iter().filter(|s| s.channel == channel && !s.private) {
        let (a, b) = (s.t0.unwrap_or(0.0), s.t1.unwrap_or(0.0));
        let best = turns
            .iter()
            .map(|t| (t, (b.min(t.t1) - a.max(t.t0)).max(0.0)))
            .filter(|(_, o)| *o > 0.0)
            .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((t, _)) = best {
            let n = labels.len() + 1;
            let label = labels.entry(t.speaker.clone()).or_insert_with(|| format!("Eux-{n}")).clone();
            out.push((s.id, label));
        }
    }
    out
}

/// Diarisation hors ligne du canal `them` (via le sidecar), puis renommage des segments.
/// Fichier audio à diariser : le son de l'appel, ou le micro pour une réunion en présentiel.
pub(super) fn diarize_file(m: &Meeting) -> &'static str {
    if m.in_person() { "me.wav" } else { "them.wav" }
}

/// Phrases à retranscrire : tout sauf les échos, chacune dans le fichier de son canal.
pub(super) fn retranscribe_items(segs: &[Segment], has_me: bool, has_them: bool) -> Vec<RetranscribeItem> {
    segs.iter()
        .filter(|s| !s.is_echo)
        .filter_map(|s| {
            let (t0, t1) = (s.t0?, s.t1?);
            let file = match s.channel.as_str() {
                "me" if has_me => "me.wav",
                "them" if has_them => "them.wav",
                _ => return None,
            };
            (t1 > t0).then(|| RetranscribeItem { id: s.id, file: file.into(), t0, t1 })
        })
        .collect()
}

/// Retranscription de fin de réunion (langue imposée, modèle plus précis que le direct).
/// Renvoie le nombre de phrases réécrites ; `Ok(0)` si désactivée ou sans audio.
pub(crate) async fn retranscribe(inner: &Inner, meeting_id: &str, superseded: &CancellationToken) -> Result<usize> {
    let Some(language) = inner.settings().final_language() else {
        return Ok(0);
    };
    // The project's language wins over the settings' (retranscription stays off when disabled).
    let language = match inner.db.get_meeting(meeting_id)? {
        Some(m) => crate::report::meeting_language(inner, &m)?.unwrap_or(language),
        None => language,
    };
    let Some(dir) = crate::paths::meeting_subdir(&crate::paths::cache_dir(), meeting_id) else { return Ok(0) };
    let segs = inner.db.segments(meeting_id, true, false)?;
    let mut items =
        retranscribe_items(&segs, recording::has_readable_wav(&dir.join("me.wav")), recording::has_readable_wav(&dir.join("them.wav")));
    let from = recording::recorded_from(&dir);
    items.retain(|i| i.t0 >= from);
    if items.is_empty() {
        return Ok(0);
    }
    let (tx, rx) = oneshot::channel();
    if !inner.send_live(LiveCmd::Retranscribe { meeting_id: meeting_id.into(), language, items, reply: tx }) {
        bail!("session en direct indisponible");
    }
    let Ok(done) = tokio::time::timeout(Duration::from_secs(3600), rx).await else {
        bail!("retranscription : délai dépassé");
    };
    let done = done.context("retranscription interrompue")??;
    if superseded.is_cancelled() {
        return Ok(0);
    }
    let mut n = 0;
    for it in done {
        let Some(old) = segs.iter().find(|s| s.id == it.id) else { continue };
        let text = it.text.trim();
        if text.is_empty() || text == old.text.trim() {
            continue;
        }
        inner.db.set_segment_text(it.id, text)?;
        let mut seg = old.clone();
        seg.text = text.to_string();
        inner.emit(CoreEvent::Segment(seg));
        n += 1;
    }
    Ok(n)
}

pub(crate) async fn diarize(inner: &Inner, meeting_id: &str, superseded: &CancellationToken) -> Result<()> {
    let meeting = inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
    let channel = if meeting.in_person() { "me" } else { "them" };
    let wav = crate::paths::meeting_subdir(&crate::paths::cache_dir(), meeting_id).map(|d| d.join(diarize_file(&meeting)));
    if !wav.as_deref().is_some_and(recording::has_readable_wav) {
        bail!("pas d'audio conservé pour cette réunion");
    }
    let (tx, rx) = oneshot::channel();
    if !inner.send_live(LiveCmd::Diarize { meeting_id: meeting_id.into(), reply: tx }) {
        bail!("session en direct indisponible");
    }
    let Ok(turns) = tokio::time::timeout(Duration::from_secs(900), rx).await else {
        bail!("diarisation : délai dépassé");
    };
    let turns = turns.context("diarisation interrompue")??;
    if superseded.is_cancelled() {
        return Ok(());
    }
    let segs = inner.db.segments(meeting_id, true, true)?;
    let assigned = reconcile_with_live(&segs, &assign_speakers_on(&segs, &turns, channel));
    let distinct: HashSet<&String> = assigned.iter().map(|(_, l)| l).collect();
    if distinct.len() < 2 {
        return Ok(()); // un seul interlocuteur : on garde « Eux »
    }
    for (id, label) in &assigned {
        inner.db.set_segment_speaker(*id, label)?;
    }
    for l in distinct {
        inner.db.upsert_speaker(meeting_id, l, None)?;
    }
    Ok(())
}
