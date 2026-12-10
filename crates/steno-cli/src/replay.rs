//! `steno replay` : simulateur du sidecar audio. Rejoue un fichier d'exemple au format du
//! protocole (docs/contracts.md §2) et répond aux commandes du cœur. Permet de tester l'app
//! et le cœur sans Mac ni micro.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// Périphériques simulés (micro intégré, AirPods, interface USB).
fn fake_devices() -> Value {
    json!({"type": "devices",
    "inputs": [
        {"id": "BuiltInMicrophoneDevice", "name": "Micro du MacBook Pro", "default": true, "transport": "builtin"},
        {"id": "AirPodsPro-UID:input", "name": "AirPods Pro", "default": false, "transport": "bluetooth"},
        {"id": "ScarlettSolo-UID", "name": "Scarlett Solo USB", "default": false, "transport": "usb"}
    ],
    "outputs": [
        {"id": "AirPodsPro-UID:output", "name": "AirPods Pro", "default": true, "transport": "bluetooth"},
        {"id": "BuiltInSpeakerDevice", "name": "Haut-parleurs du MacBook Pro", "default": false, "transport": "builtin"}
    ]})
}

fn is_type(v: &Value, kind: &str) -> bool {
    v.get("type").and_then(|t| t.as_str()) == Some(kind)
}

/// Dates a replayed line `now` (`steno_core::now_iso`), when it is sent, rather than with the
/// file's own date. A real sidecar dates a sentence when it was heard (start of the capture plus
/// `t1`, local time): a line is sent once its `t1` is due, so the file's spacing is kept, divided
/// by the speed (all at once at speed 0). Without this, a meeting replayed on another day holds
/// sentences dated days before it started, and a voice request gets no sentence said just before
/// it as context.
fn dated(ev: &mut Value, now: &str) {
    if ev.get("ts").is_some() {
        ev["ts"] = json!(now);
    }
}

/// Answer to `calendar_events`: like the real sidecars, only the events that overlap
/// [`from`, `to`) (each bound optional). An event or a bound that does not parse as RFC 3339
/// does not filter anything out.
fn calendar_reply(calendar: &[Value], from: Option<&str>, to: Option<&str>) -> Value {
    let parse = |s: Option<&str>| s.and_then(steno_protocol::parse_rfc3339).map(|t| t.timestamp());
    let (from, to) = (parse(from), parse(to));
    let events: Vec<&Value> = calendar
        .iter()
        .filter(|e| {
            let start = parse(e.get("start").and_then(|s| s.as_str()));
            let end = parse(e.get("end").and_then(|s| s.as_str()));
            let ends_after_from = match (end, from) {
                (Some(end), Some(from)) => end > from,
                _ => true,
            };
            let starts_before_to = match (start, to) {
                (Some(start), Some(to)) => start < to,
                _ => true,
            };
            ends_after_from && starts_before_to
        })
        .collect();
    json!({"type": "calendar", "events": events})
}

/// Replay file read at most (bytes): about 190 times the 45-minute sample meeting
/// (`fixtures/daily-45min.jsonl`, 87 KB), i.e. over 100 hours of meeting at the same pace.
const MAX_REPLAY_BYTES: u64 = 16 * 1024 * 1024;

/// `speed` : facteur d'accélération (0 = aussi vite que possible).
/// Answers `transcribe_file` as a sidecar would, without reading the recording's sound: the file's
/// sentences (asides left out) become the recording's, a speaker per channel. A missing file ends
/// with `file_failed`, a file named `*damaged*` with `file_damaged` (for tests).
fn transcribe_file(c: &Value, events: &[Value]) {
    let id = c.get("request_id").cloned().unwrap_or(Value::Null);
    let file = c.get("file").and_then(|f| f.as_str()).unwrap_or("");
    let error = |code: steno_protocol::ErrorCode, message: &str| {
        emit(&json!({"type": "error", "code": code.as_str(), "message": message, "recoverable": true}));
    };
    if !Path::new(file).is_file() {
        return error(steno_protocol::ErrorCode::FileFailed, "Fichier introuvable.");
    }
    if file.contains("damaged") {
        return error(steno_protocol::ErrorCode::FileDamaged, "Fichier endommagé ou incomplet.");
    }
    let sentences: Vec<&Value> =
        events.iter().filter(|e| is_type(e, "segment") && !e.get("private").and_then(|p| p.as_bool()).unwrap_or(false)).collect();
    let total = sentences.iter().filter_map(|s| s.get("t1").and_then(|t| t.as_f64())).fold(0.0, f64::max);
    let progress =
        |stage: &str, done: f64| emit(&json!({"type": "file_progress", "request_id": id, "stage": stage, "done": done, "total": total}));
    progress("decode", 0.0);
    progress("decode", total);
    progress("transcribe", 0.0);
    let mut turns = vec![];
    for s in &sentences {
        let (t0, t1) = (s.get("t0").cloned().unwrap_or(json!(0.0)), s.get("t1").cloned().unwrap_or(json!(0.0)));
        emit(&json!({"type": "file_segment", "request_id": id, "t0": t0, "t1": t1, "text": s.get("text").cloned().unwrap_or_default()}));
        let speaker = if s.get("channel").and_then(|c| c.as_str()) == Some("me") { "S1" } else { "S2" };
        turns.push(json!({"t0": t0, "t1": t1, "speaker": speaker}));
    }
    progress("transcribe", total);
    let diarize = c.get("diarize").and_then(|d| d.as_bool()).unwrap_or(false);
    if diarize && !sentences.is_empty() {
        progress("diarize", 0.0);
        progress("diarize", total);
    }
    if !diarize {
        turns.clear();
    }
    emit(&json!({"type": "file_done", "request_id": id, "duration": total, "turns": turns}));
}

pub(crate) fn run(file: &Path, speed: f64, exit_at_end: bool) -> Result<()> {
    // Read with a bound: the size a file declares says nothing of a device or a pipe.
    let bytes = steno_core::read_bounded_file(file, MAX_REPLAY_BYTES).with_context(|| format!("lecture de {}", file.display()))?;
    let text = String::from_utf8(bytes).with_context(|| format!("{} n'est pas un fichier texte (UTF-8)", file.display()))?;
    let lines: Vec<Value> = text.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect();
    // `calendar` lines are the simulated calendar: they answer `calendar_events` and are not
    // replayed as events. With none, there is no calendar source (`calendar: unknown`).
    let (calendar_lines, events): (Vec<Value>, Vec<Value>) = lines.into_iter().partition(|v| is_type(v, "calendar"));
    let calendar: Vec<Value> =
        calendar_lines.iter().filter_map(|c| c.get("events").and_then(|e| e.as_array())).flatten().cloned().collect();
    let permissions = json!({"type": "permissions", "microphone": "granted", "system_audio": "granted", "accessibility": "granted",
                             "calendar": if calendar_lines.is_empty() { "unknown" } else { "granted" }});

    // Commandes du cœur sur un fil dédié.
    let (tx, rx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
        let _ = tx.send(json!({"cmd": "shutdown"}));
    });

    emit(&json!({"type": "ready", "version": env!("CARGO_PKG_VERSION"), "asr": "replay"}));
    emit(&permissions);
    emit(&fake_devices());

    // Comme le vrai sidecar : l'appel Teams est annoncé tout de suite, mais rien n'est capté
    // avant la commande `start` ; `stop` met la capture en pause (reprise au `start` suivant).
    let mut aside = false;
    let mut capturing = false;
    let handle_cmd = |c: &Value, aside: &mut bool, capturing: &mut bool| -> bool {
        match c.get("cmd").and_then(|x| x.as_str()).unwrap_or("") {
            "start" => {
                *capturing = true;
                emit(&json!({"type": "state", "state": "listening"}));
            }
            "stop" => {
                *capturing = false;
                emit(&json!({"type": "state", "state": "stopped"}));
            }
            "pause" => {
                *capturing = false;
                emit(&json!({"type": "state", "state": "paused"}));
            }
            "resume" => {
                *capturing = true;
                emit(&json!({"type": "state", "state": "listening"}));
            }
            "aside" => *aside = c.get("on").and_then(|x| x.as_bool()).unwrap_or(false),
            // Liste des apps surveillées : le rejeu annonce les appels du fichier tels quels.
            // Micro coupé : sans effet sur un rejeu (les phrases du fichier sont déjà écrites).
            "watch" | "set_input" | "play" | "mute" => {}
            "devices" => emit(&fake_devices()),
            "wake_test" => emit(&json!({"type": "wake_test", "text": "Sténo, cherche quelque chose."})),
            // The core recognises the failure by its code, whatever the message says.
            "diarize" => emit(&json!({"type": "error", "code": steno_protocol::ErrorCode::DiarizeFailed.as_str(),
                                      "message": "Diarization is not available in the simulation", "recoverable": true})),
            // Rejeu : pas d'audio, la transcription du fichier est gardée telle quelle.
            "retranscribe" => emit(&json!({"type": "retranscription", "meeting_id": c["meeting_id"], "items": []})),
            "calendar_events" => {
                emit(&calendar_reply(&calendar, c.get("from").and_then(|x| x.as_str()), c.get("to").and_then(|x| x.as_str())));
            }
            "transcribe_file" => transcribe_file(c, &events),
            // A replayed import is over before a cancel can reach it.
            "cancel_file" => emit(&json!({"type": "error", "code": steno_protocol::ErrorCode::FileCancelled.as_str(),
                                          "message": "Transcription du fichier annulée.", "recoverable": true})),
            "permissions" | "request_permission" => emit(&permissions),
            "shutdown" => return false,
            _ => emit(&json!({"type": "error", "code": "bad_command", "message": c.to_string(), "recoverable": true})),
        }
        true
    };

    let mut idx = 0;
    // Événements d'en-tête (appel Teams, état) avant la première phrase.
    while idx < events.len() && events[idx].get("type").and_then(|t| t.as_str()) != Some("segment") {
        if matches!(events[idx].get("type").and_then(|t| t.as_str()), Some("teams_call" | "call")) {
            emit(&events[idx]);
        }
        idx += 1;
    }
    // Horloge de rejeu : (instant réel, t1 du fichier) au dernier (re)démarrage.
    let mut anchor: Option<(Instant, f64)> = None;
    while idx < events.len() {
        if !capturing {
            anchor = None;
            match rx.recv() {
                Ok(c) => {
                    if !handle_cmd(&c, &mut aside, &mut capturing) {
                        return Ok(());
                    }
                    continue;
                }
                Err(_) => return Ok(()),
            }
        }
        let mut ev = events[idx].clone();
        if let Some(t1) = ev.get("t1").and_then(|t| t.as_f64()) {
            let (at, base) = *anchor.get_or_insert((Instant::now(), t1));
            if speed > 0.0 {
                let due = Duration::from_secs_f64(((t1 - base) / speed).max(0.0));
                let mut interrupted = false;
                loop {
                    let now = at.elapsed();
                    if now >= due {
                        break;
                    }
                    match rx.recv_timeout(due - now) {
                        Ok(c) => {
                            if !handle_cmd(&c, &mut aside, &mut capturing) {
                                return Ok(());
                            }
                            if !capturing {
                                interrupted = true;
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(_) => return Ok(()),
                    }
                }
                if interrupted {
                    continue;
                }
            }
        }
        while let Ok(c) = rx.try_recv() {
            if !handle_cmd(&c, &mut aside, &mut capturing) {
                return Ok(());
            }
        }
        if !capturing {
            continue;
        }
        if aside && ev.get("channel").and_then(|c| c.as_str()) == Some("me") {
            ev["private"] = json!(true);
        }
        dated(&mut ev, &steno_core::now_iso());
        emit(&ev);
        idx += 1;
    }
    if exit_at_end {
        std::thread::sleep(Duration::from_millis(300));
        return Ok(());
    }
    // Reste en vie (comme un vrai sidecar) jusqu'à `shutdown` ou la fin de stdin.
    while let Ok(c) = rx.recv() {
        if !handle_cmd(&c, &mut aside, &mut capturing) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A replayed sentence carries the time it is sent at; the other
    /// fields are kept, and a line without a date gets none.
    #[test]
    fn replayed_lines_are_dated_when_sent() {
        let now = "2026-12-05T14:03:09+01:00";
        let mut segment = json!({"type": "segment", "ts": "2026-11-26T10:40:44+01:00", "t0": 641.1, "t1": 644.6,
                                 "channel": "me", "text": "Sténo, cherche les erreurs.", "private": false});
        dated(&mut segment, now);
        assert_eq!(segment["ts"], "2026-12-05T14:03:09+01:00");
        assert_eq!((segment["t0"].as_f64(), segment["t1"].as_f64()), (Some(641.1), Some(644.6)));
        assert_eq!(segment["text"], "Sténo, cherche les erreurs.");
        let mut call = json!({"type": "teams_call", "active": true, "title": "Daily ORION"});
        dated(&mut call, now);
        assert!(call.get("ts").is_none());
    }
}
