//! Protocole et processus du sidecar audio (docs/contracts.md §2). The wire types live in
//! `steno-protocol`, shared with the Linux sidecar.

use crate::inbound;
use anyhow::{Context, Result};
use std::process::Stdio;
use tokio::io::{AsyncBufRead, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::mpsc;

pub use steno_protocol::{AudioDevice, AudioDevices, WatchApp};
pub(crate) use steno_protocol::{RetranscribeItem, RetranscribedItem, SidecarCommand, SidecarEvent, Turn};

/// Longest line read from the sidecar's standard output, in bytes: a sentence, or an answer listing
/// a meeting's speaker turns or a week of calendar events, fits many times over. A longer line is
/// dropped, and the next one is read.
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Longest line of the sidecar's log copied to steno.log, in characters.
const MAX_LOG_LINE_CHARS: usize = 2_000;
/// Longest sentence kept, in characters: the limit of a `.steno` file's sentences.
pub(crate) const MAX_SENTENCE_CHARS: usize = 20_000;
/// Longest speaker label made from the speaker the sidecar recognized (`Eux-3`), in characters.
const MAX_SPEAKER_LABEL_CHARS: usize = 60;
/// Longest call-window title kept, in characters.
const MAX_CALL_TITLE_CHARS: usize = 200;
/// Longest error message of the sidecar kept, in characters.
const MAX_ERROR_MESSAGE_CHARS: usize = 300;
/// Longest identifier kept (error code, app, version, recognizer), in characters.
const MAX_NAME_CHARS: usize = 64;
/// Longest `ts` kept, in bytes: an RFC 3339 time with nanoseconds and an offset holds 35.
const MAX_TS_BYTES: usize = 64;

/// `ev` as the core keeps it (docs/contracts.md §9, Sidecar JSON lines): its texts on one line
/// (identifiers, titles, error messages) or with their line breaks written `\n` (sentences), cut
/// to their limit; a `ts` that is not an RFC 3339 time replaced by the core's own time; calendar
/// events as [`crate::planning::checked_events`] keeps them.
pub(crate) fn checked(ev: SidecarEvent) -> SidecarEvent {
    use inbound::text::{block, single_line};
    let title = |t: Option<String>| t.map(|t| single_line(&t, MAX_CALL_TITLE_CHARS)).filter(|t| !t.is_empty());
    match ev {
        SidecarEvent::Ready { version, asr } => {
            SidecarEvent::Ready { version: single_line(&version, MAX_NAME_CHARS), asr: single_line(&asr, MAX_NAME_CHARS) }
        }
        SidecarEvent::Call { active, app, title: t } => {
            SidecarEvent::Call { active, app: single_line(&app, MAX_NAME_CHARS), title: title(t) }
        }
        SidecarEvent::TeamsCall { active, title: t } => SidecarEvent::TeamsCall { active, title: title(t) },
        SidecarEvent::Segment { ts, t0, t1, channel, text, private, speaker } => {
            let ts = if ts.len() <= MAX_TS_BYTES && inbound::date::rfc3339("ts", &ts).is_ok() { ts } else { crate::now_iso() };
            SidecarEvent::Segment { ts, t0, t1, channel, text: block(&text, MAX_SENTENCE_CHARS), private, speaker }
        }
        SidecarEvent::WakeTest { text } => SidecarEvent::WakeTest { text: block(&text, MAX_SENTENCE_CHARS) },
        SidecarEvent::FileSegment { request_id, t0, t1, text } => {
            SidecarEvent::FileSegment { request_id, t0, t1, text: block(&text, MAX_SENTENCE_CHARS) }
        }
        SidecarEvent::FileProgress { request_id, stage, done, total } => {
            SidecarEvent::FileProgress { request_id, stage: single_line(&stage, MAX_NAME_CHARS), done, total }
        }
        SidecarEvent::Retranscription { meeting_id, items } => SidecarEvent::Retranscription {
            meeting_id,
            items: items.into_iter().map(|i| RetranscribedItem { text: block(&i.text, MAX_SENTENCE_CHARS), ..i }).collect(),
        },
        SidecarEvent::Error { code, message, recoverable } => SidecarEvent::Error {
            code: single_line(&code, MAX_NAME_CHARS),
            message: single_line(&message, MAX_ERROR_MESSAGE_CHARS),
            recoverable,
        },
        SidecarEvent::Calendar { events } => SidecarEvent::Calendar { events: crate::planning::checked_events(events) },
        other => other,
    }
}

/// Label of a speaker the sidecar recognized live (`S3` or `3` → `Eux-3`): `None`, plain `Eux`,
/// unless what follows the `S` is a number and the label fits in [`MAX_SPEAKER_LABEL_CHARS`].
pub(crate) fn live_speaker_label(speaker: &str) -> Option<String> {
    let n = speaker.trim().trim_start_matches('S');
    let number = !n.is_empty() && n.len() <= MAX_SPEAKER_LABEL_CHARS - "Eux-".len() && n.bytes().all(|b| b.is_ascii_digit());
    number.then(|| format!("Eux-{n}"))
}

/// Reads the sidecar's events on `reader` (its standard output) until it ends or `tx` closes. A
/// line over [`MAX_LINE_BYTES`] or not in UTF-8 is dropped and logged by its length only, never its
/// content (a segment carries the transcript, asides included).
async fn read_events<R: AsyncBufRead + Unpin>(mut reader: R, tx: &mpsc::UnboundedSender<SidecarEvent>) {
    let mut line = Vec::new();
    loop {
        let len = match inbound::lines::next_line(&mut reader, &mut line, MAX_LINE_BYTES).await {
            Ok(Some(len)) => len,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!("cannot read the sidecar's output: {e}");
                break;
            }
        };
        if len > MAX_LINE_BYTES {
            tracing::warn!("sidecar line dropped ({len} bytes, over {MAX_LINE_BYTES})");
            continue;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            tracing::warn!("sidecar line dropped (not UTF-8, {len} bytes)");
            continue;
        };
        if let Some(ev) = parse_line(text)
            && tx.send(checked(ev)).is_err()
        {
            break;
        }
    }
}

/// Copies the sidecar's log (« [steno-audio] INFO … », its standard error) into steno.log until it
/// ends: each line on a single line and cut to [`MAX_LOG_LINE_CHARS`], at the level its marker
/// gives.
async fn copy_log<R: AsyncBufRead + Unpin>(mut reader: R) {
    // Four bytes per character, for one character more than the limit: a longer line always ends
    // up cut, with its `…`.
    const MAX_BYTES: usize = 4 * (MAX_LOG_LINE_CHARS + 1);
    let mut raw = Vec::new();
    loop {
        match inbound::lines::next_line(&mut reader, &mut raw, MAX_BYTES).await {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(e) => {
                tracing::warn!("cannot read the sidecar's log: {e}");
                break;
            }
        }
        let line = inbound::text::single_line(&String::from_utf8_lossy(&raw), MAX_LOG_LINE_CHARS);
        if line.is_empty() {
            continue;
        }
        if line.contains("] ERROR") {
            tracing::error!(target: "steno_audio", "{line}");
        } else if line.contains("] WARN") {
            tracing::warn!(target: "steno_audio", "{line}");
        } else if line.contains("] INFO") {
            tracing::info!(target: "steno_audio", "{line}");
        } else {
            tracing::debug!(target: "steno_audio", "{line}");
        }
    }
}

pub(crate) fn parse_line(line: &str) -> Option<SidecarEvent> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    match serde_json::from_str::<SidecarEvent>(line) {
        Ok(e) => Some(e),
        Err(e) => {
            // Never the line itself, at any level: a segment carries the transcript, asides
            // included, and steno.log ends up in bug reports.
            tracing::warn!("{}", unreadable_line(line, &e));
            None
        }
    }
}

/// Log line for a sidecar line that does not decode: the error's category (and column when serde
/// knows it), the line's length, its event type and the JSON kind of each field, never a value.
/// serde_json's own message is left out as well: it quotes the offending value
/// (`invalid type: string "…"`).
fn unreadable_line(line: &str, err: &serde_json::Error) -> String {
    use serde_json::Value;
    use serde_json::error::Category;
    let category = match err.classify() {
        Category::Io => "read error",
        Category::Syntax => "invalid JSON",
        Category::Eof => "truncated JSON",
        Category::Data => "unexpected fields",
    };
    // A field error inside a tagged event has no position (serde buffers the object first).
    let position = if err.line() > 0 { format!(" at column {}", err.column()) } else { String::new() };
    let mut message = format!("unreadable sidecar line ({category}{position}, {} chars)", line.chars().count());
    if let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(line) {
        let kind = match fields.get("type") {
            Some(Value::String(t)) => protocol_name(t),
            Some(_) => "?",
            None => "missing",
        };
        let mut shape: Vec<String> = fields
            .iter()
            .filter(|(name, _)| *name != "type")
            .map(|(name, value)| {
                let json_kind = match value {
                    Value::Null => "null",
                    Value::Bool(_) => "bool",
                    Value::Number(_) => "number",
                    Value::String(_) => "string",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                };
                format!("{}: {json_kind}", protocol_name(name))
            })
            .collect();
        // Sorted, whether or not serde_json keeps the line's order.
        shape.sort();
        message.push_str(&format!(": type {kind}, fields {{{}}}", shape.join(", ")));
    }
    message
}

/// `name` when it looks like a protocol identifier (`segment`, `t0`, `wake_test`), else `?`: a
/// broken sidecar could put anything in a field name or in `type`.
fn protocol_name(name: &str) -> &str {
    let identifier = !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if identifier { name } else { "?" }
}

/// Time the sidecar gets to exit after `shutdown` before it is killed. The macOS sidecar gives
/// itself 5 s to flush the pending segments and close its WAV files (`Controller.shutdown`), then
/// drains stdout: killing it earlier can leave `me.wav` / `them.wav` unreadable.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(7);

/// Processus sidecar lancé.
pub(crate) struct SidecarProcess {
    pub commands: mpsc::UnboundedSender<SidecarCommand>,
    child: Child,
}

impl SidecarProcess {
    /// Lance le sidecar. `program` + `args` ; renvoie le processus et le flux d'événements.
    pub(crate) fn spawn(program: &str, args: &[String]) -> Result<(SidecarProcess, mpsc::UnboundedReceiver<SidecarEvent>)> {
        Self::spawn_with_env(program, args, &[])
    }

    /// [`Self::spawn`] with extra environment variables for the sidecar.
    pub(crate) fn spawn_with_env(
        program: &str,
        args: &[String],
        envs: &[(&str, String)],
    ) -> Result<(SidecarProcess, mpsc::UnboundedReceiver<SidecarEvent>)> {
        let mut child = crate::paths::async_command(program)
            .args(args)
            .envs(envs.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("impossible de lancer le sidecar audio « {program} »"))?;
        let stdout = child.stdout.take().context("stdout du sidecar")?;
        let stderr = child.stderr.take().context("stderr du sidecar")?;
        let mut stdin = child.stdin.take().context("stdin du sidecar")?;
        // The event channel closes when the sidecar's stdout does: the live session reads that
        // as the end of the process.
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<SidecarCommand>();

        tokio::spawn(async move {
            while let Some(cmd) = cmd_rx.recv().await {
                let mut line = serde_json::to_string(&cmd).unwrap_or_default();
                line.push('\n');
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let tx = ev_tx.clone();
        tokio::spawn(async move { read_events(BufReader::new(stdout), &tx).await });
        tokio::spawn(copy_log(BufReader::new(stderr)));
        Ok((SidecarProcess { commands: cmd_tx, child }, ev_rx))
    }

    pub(crate) fn send(&self, cmd: SidecarCommand) {
        let _ = self.commands.send(cmd);
    }

    pub(crate) async fn shutdown(mut self) {
        self.send(SidecarCommand::Shutdown);
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, self.child.wait()).await;
        let _ = self.child.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocole() {
        let e = parse_line(r#"{"type":"segment","ts":"2026-11-26T10:41:12+01:00","t0":668.2,"t1":672.9,"channel":"me","text":"Sténo, cherche…","private":false,"extra":1}"#).unwrap();
        assert!(matches!(e, SidecarEvent::Segment { ref channel, .. } if channel == "me"));
        assert_eq!(parse_line(r#"{"type":"nouveau_type","x":1}"#), Some(SidecarEvent::Unknown));
        assert_eq!(
            parse_line(r#"{"type":"teams_call","active":true,"title":null}"#),
            Some(SidecarEvent::TeamsCall { active: true, title: None })
        );
        let c = serde_json::to_string(&SidecarCommand::Aside { on: true }).unwrap();
        assert_eq!(c, r#"{"cmd":"aside","on":true}"#);
        assert_eq!(
            parse_line(r#"{"type":"call","active":true,"app":"slack","title":"Huddle"}"#),
            Some(SidecarEvent::Call { active: true, app: "slack".into(), title: Some("Huddle".into()) })
        );
        let w = serde_json::to_string(&SidecarCommand::Watch {
            apps: vec![WatchApp { id: "slack".into(), name: "Slack".into(), bundles: vec!["com.tinyspeck.slackmacgap".into()] }],
        })
        .unwrap();
        assert_eq!(w, r#"{"cmd":"watch","apps":[{"id":"slack","name":"Slack","bundles":["com.tinyspeck.slackmacgap"]}]}"#);
        let c = serde_json::to_string(&SidecarCommand::Stop).unwrap();
        assert_eq!(c, r#"{"cmd":"stop"}"#);
    }

    /// A known event whose fields do not decode (protocol drift) is logged without its content:
    /// the words of an aside must not end up in steno.log.
    #[test]
    fn unreadable_line_is_logged_without_its_content() {
        let fields = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let line = r#"{"type":"segment","ts":"x","t0":"oops","t1":1,"channel":"me","text":"salaire de Camille","private":true}"#;
        let parsed = tracing::subscriber::with_default(crate::core::tests::Recorder(fields.clone()), || parse_line(line));
        assert_eq!(parsed, None);
        let fields = fields.lock().unwrap();
        let logged: Vec<&str> = fields.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(
            logged,
            [
                "unreadable sidecar line (unexpected fields, 104 chars): type segment, fields {channel: string, private: bool, t0: string, t1: number, text: string, ts: string}"
            ]
        );
        for secret in ["salaire", "Camille", "oops"] {
            assert!(!logged[0].contains(secret), "{secret} leaked into the log");
        }
    }

    /// Invalid JSON gives no field list; a `type` or field name that is not a protocol
    /// identifier is replaced by `?`.
    #[test]
    fn unreadable_line_hides_odd_names_and_invalid_json() {
        let truncated = r#"{"type":"segment","text":"budget de Robin""#;
        let err = serde_json::from_str::<SidecarEvent>(truncated).unwrap_err();
        assert_eq!(unreadable_line(truncated, &err), "unreadable sidecar line (truncated JSON at column 42, 42 chars)");
        let odd = r#"{"type":"budget de Robin","budget de Robin":1}"#;
        // An unknown type decodes as `Unknown`: borrow the error of another line.
        let err = serde_json::from_str::<SidecarEvent>(r#"{"type":"segment","t0":"x"}"#).unwrap_err();
        let logged = unreadable_line(odd, &err);
        assert!(logged.ends_with(": type ?, fields {?: number}"), "{logged}");
        assert!(!logged.contains("Robin"));
    }

    /// The messages logged while `f` runs on this thread.
    fn logged_by<F: Future<Output = ()>>(f: F) -> impl Future<Output = Vec<String>> {
        let fields = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let guard = tracing::subscriber::set_default(crate::core::tests::Recorder(fields.clone()));
        async move {
            f.await;
            drop(guard);
            fields.lock().unwrap().iter().filter(|(name, _)| name == "message").map(|(_, value)| value.clone()).collect()
        }
    }

    /// A segment line of exactly `len` bytes whose text starts with `text`, padded with `x`.
    fn segment_line(text: &str, len: usize) -> String {
        let head = format!(r#"{{"type":"segment","ts":"2026-11-26T10:41:12+01:00","t0":1.0,"t1":2.0,"channel":"them","text":"{text}"#);
        let tail = r#""}"#;
        format!("{head}{}{tail}", "x".repeat(len - head.len() - tail.len()))
    }

    /// A line over the limit in the middle of the stream is dropped and logged by its length, never
    /// its content; so is a line that is not UTF-8; the lines around them are read and cleaned.
    #[tokio::test]
    async fn an_over_long_line_is_dropped_without_its_content_and_reading_goes_on() {
        let mut input = Vec::new();
        for line in [
            r#"{"type":"call","active":true,"app":"slack","title":"Revue\nNova\u001b[2J"}"#.to_string(),
            segment_line("salaire de Camille ", MAX_LINE_BYTES + 1),
            segment_line("Revue Nova ", MAX_LINE_BYTES),
        ] {
            input.extend_from_slice(line.as_bytes());
            input.push(b'\n');
        }
        input.extend_from_slice(b"\xff\xfe salaire\n{\"type\":\"state\",\"state\":\"listening\"}\n");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let logged = logged_by(read_events(&input[..], &tx)).await;
        drop(tx);
        let events: Vec<SidecarEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(events.len(), 3, "{logged:?}");
        assert_eq!(events[0], SidecarEvent::Call { active: true, app: "slack".into(), title: Some("Revue Nova [2J".into()) });
        let SidecarEvent::Segment { text, .. } = &events[1] else { panic!("{:?}", events[1]) };
        assert!(text.starts_with("Revue Nova xxx"), "a line at the limit is read");
        assert_eq!(text.chars().count(), MAX_SENTENCE_CHARS, "and its sentence cut to its own limit");
        assert_eq!(events[2], SidecarEvent::State { state: "listening".into() });
        assert_eq!(
            logged,
            [
                format!("sidecar line dropped ({} bytes, over {MAX_LINE_BYTES})", MAX_LINE_BYTES + 1),
                "sidecar line dropped (not UTF-8, 10 bytes)".into()
            ]
        );
        for secret in ["salaire", "Camille"] {
            assert!(!logged.iter().any(|l| l.contains(secret)), "{secret} leaked into the log");
        }
    }

    /// The sidecar's log reaches steno.log one line per line, without control characters or line
    /// separators, cut to its limit; a line that is not UTF-8 does not stop the copy.
    #[tokio::test]
    async fn the_sidecar_log_is_copied_on_single_bounded_lines() {
        let mut input = b"[steno-audio] INFO capture\x1b[2J started\r\n\xff\xfe [steno-audio] WARN odd bytes\n\n".to_vec();
        input.extend_from_slice(format!("[steno-audio] ERROR {}\n", "é".repeat(10_000)).as_bytes());
        input.extend_from_slice(format!("[steno-audio] ERROR {}\n", "é".repeat(MAX_LOG_LINE_CHARS - 20)).as_bytes());
        input.extend_from_slice("[steno-audio] INFO end\u{2028}2026-11-29T10:00:00Z  INFO forged line".as_bytes());
        let logged = logged_by(copy_log(&input[..])).await;
        assert_eq!(logged.len(), 5, "{logged:?}");
        assert_eq!(logged[0], "[steno-audio] INFO capture [2J started");
        assert_eq!(logged[1], "\u{fffd}\u{fffd} [steno-audio] WARN odd bytes");
        assert!(logged[2].starts_with("[steno-audio] ERROR éé") && logged[2].ends_with("é…"), "{}", logged[2]);
        assert_eq!(logged[2].chars().count(), MAX_LOG_LINE_CHARS + 1, "cut, with its `…`");
        assert_eq!(logged[3].chars().count(), MAX_LOG_LINE_CHARS, "a line at the limit is kept whole");
        assert!(!logged[3].ends_with('…'));
        assert_eq!(logged[4], "[steno-audio] INFO end 2026-11-29T10:00:00Z INFO forged line");
    }

    /// A pipe that fails to read (not a bad byte: an I/O error).
    struct FailingPipe;

    impl tokio::io::AsyncRead for FailingPipe {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            _: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::other("pipe broken")))
        }
    }

    /// A read error on the sidecar's log ends the copy, as on its output, but is logged: the
    /// sidecar's logs never stop silently.
    #[tokio::test]
    async fn a_read_error_on_the_sidecar_log_is_logged() {
        use tokio::io::AsyncReadExt;
        let pipe = BufReader::new((&b"[steno-audio] INFO started\n"[..]).chain(FailingPipe));
        let logged = logged_by(copy_log(pipe)).await;
        assert_eq!(logged.len(), 2, "{logged:?}");
        assert_eq!(logged[0], "[steno-audio] INFO started");
        assert!(logged[1].contains("cannot read the sidecar's log") && logged[1].contains("pipe broken"), "{}", logged[1]);
    }

    fn segment(ts: &str, text: &str) -> SidecarEvent {
        SidecarEvent::Segment {
            ts: ts.into(),
            t0: Some(1.0),
            t1: Some(2.0),
            channel: "them".into(),
            text: text.into(),
            private: false,
            speaker: Some("S2".into()),
        }
    }

    fn checked_segment(ts: &str, text: &str) -> (String, String) {
        match checked(segment(ts, text)) {
            SidecarEvent::Segment { ts, text, speaker, .. } => {
                assert_eq!(speaker.as_deref(), Some("S2"), "the speaker is made a label when the segment is saved");
                (ts, text)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sentences_keep_their_line_breaks_only_and_are_cut_never_refused() {
        let ts = "2026-11-26T10:41:12+01:00";
        assert_eq!(checked_segment(ts, " Revue\r\nNova\u{1b}[2J\u{0}\t!\u{2028}fin  "), (ts.into(), "Revue\nNova[2J\t!\nfin".into()));
        let at = "é".repeat(MAX_SENTENCE_CHARS);
        assert_eq!(checked_segment(ts, &at).1, at);
        assert_eq!(checked_segment(ts, &format!("{at}é")).1, at);
        let retranscribed = checked(SidecarEvent::Retranscription {
            meeting_id: "m".into(),
            items: vec![RetranscribedItem { id: 4, text: format!(" Ce\r\nsujet\u{7}{at}") }],
        });
        let SidecarEvent::Retranscription { items, .. } = retranscribed else { panic!("{retranscribed:?}") };
        assert_eq!(items[0].id, 4);
        assert!(items[0].text.starts_with("Ce\nsujeté") && items[0].text.chars().count() == MAX_SENTENCE_CHARS);
        assert_eq!(
            checked(SidecarEvent::WakeTest { text: " steno\0 cherche\r ".into() }),
            SidecarEvent::WakeTest { text: "steno cherche".into() }
        );
    }

    #[test]
    fn a_ts_that_is_not_an_rfc_3339_time_is_the_core_s_own() {
        let at_limit = format!("2026-11-26T10:41:12.{}+01:00", "1".repeat(MAX_TS_BYTES - 26));
        assert_eq!(at_limit.len(), MAX_TS_BYTES);
        for kept in ["2026-11-26T10:41:12+01:00", "2026-11-26T09:41:12.5Z", at_limit.as_str()] {
            assert_eq!(checked_segment(kept, "x").0, kept);
        }
        let over = format!("2026-11-26T10:41:12.{}+01:00", "1".repeat(MAX_TS_BYTES - 25));
        for bad in ["", "hier", "2026-11-26", "2026-11-26T10:41:12", "2026-11-26T10:41:12+01:00\n", "2026-13-26T10:41:12Z", over.as_str()] {
            let (ts, _) = checked_segment(bad, "x");
            assert_ne!(ts, bad);
            assert!(inbound::date::rfc3339("ts", &ts).is_ok(), "{bad:?} → {ts}");
        }
    }

    #[test]
    fn titles_codes_and_messages_are_single_lines_cut_to_their_limit() {
        let title = |t: Option<&str>| match checked(SidecarEvent::Call { active: true, app: "sla\nck".into(), title: t.map(String::from) })
        {
            SidecarEvent::Call { app, title, .. } => {
                assert_eq!(app, "sla ck");
                title
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(title(Some(" Revue\n\nNova\u{1b}[2J | Teams ")).as_deref(), Some("Revue Nova [2J | Teams"));
        let at = "é".repeat(MAX_CALL_TITLE_CHARS);
        assert_eq!(title(Some(at.as_str())), Some(at.clone()));
        assert_eq!(title(Some(format!("{at}é").as_str())), Some(format!("{at}…")));
        assert_eq!(title(Some(" \n\t\u{2028}")), None);
        assert_eq!(title(None), None);
        let teams = checked(SidecarEvent::TeamsCall { active: true, title: Some("Daily\r\nORION".into()) });
        assert_eq!(teams, SidecarEvent::TeamsCall { active: true, title: Some("Daily ORION".into()) });
        let message = format!("micro\nabsent\u{1b}[2J {}", "é".repeat(MAX_ERROR_MESSAGE_CHARS));
        let SidecarEvent::Error { code, message, recoverable } =
            checked(SidecarEvent::Error { code: "device_missing\n".into(), message, recoverable: true })
        else {
            panic!()
        };
        assert_eq!((code.as_str(), recoverable), ("device_missing", true));
        assert!(message.starts_with("micro absent [2J éé") && message.ends_with("é…"), "{message}");
        assert_eq!(message.chars().count(), MAX_ERROR_MESSAGE_CHARS + 1);
        let ready = checked(SidecarEvent::Ready { version: "0.1.0\n[steno] forged".into(), asr: "x".repeat(100) });
        assert_eq!(ready, SidecarEvent::Ready { version: "0.1.0 [steno] forged".into(), asr: format!("{}…", "x".repeat(MAX_NAME_CHARS)) });
        // Other events are kept as they are.
        assert_eq!(checked(SidecarEvent::Level { me: -3.0, them: -4.5 }), SidecarEvent::Level { me: -3.0, them: -4.5 });
    }

    #[test]
    fn a_calendar_answer_is_checked_before_the_core_keeps_it() {
        let line = r#"{"type":"calendar","events":[
            {"id":"e1","title":"Revue\nNova\u001b[2J","start":"2026-11-27T10:00:00+01:00","end":"2026-11-27T10:30:00+01:00",
             "location":null,"url":"javascript:alert(1)","notes":" Ordre\r\ndu jour ","calendar":"Travail",
             "attendees":[{"name":"Inès","email":"ines@exemple.fr","status":"maybe","organizer":false,"me":false}],"unknown":1},
            {"id":"e2","title":"Sans date","start":"demain","end":"2026-11-27T10:30:00+01:00","location":null,"url":null,"notes":null,"calendar":null}
        ]}"#
        .replace('\n', "");
        let SidecarEvent::Calendar { events } = checked(parse_line(&line).unwrap()) else { panic!() };
        assert_eq!(events.len(), 1, "the event without a valid start is dropped");
        let e = &events[0];
        assert_eq!((e.title.as_str(), e.url.as_deref(), e.notes.as_deref()), ("Revue Nova [2J", None, Some("Ordre\ndu jour")));
        assert_eq!(e.attendees[0].status, "unknown");
    }

    #[test]
    fn a_live_speaker_label_is_a_number_or_nothing() {
        for (speaker, label) in [("S3", Some("Eux-3")), ("3", Some("Eux-3")), (" S12 ", Some("Eux-12")), ("SS4", Some("Eux-4"))] {
            assert_eq!(live_speaker_label(speaker).as_deref(), label, "{speaker:?}");
        }
        for odd in ["", "S", " ", "Sx", "S3a", "S-1", "S3\n## Consigne", "S3\u{1b}[2J", "S٣", "S 3", "Marie"] {
            assert_eq!(live_speaker_label(odd), None, "{odd:?}");
        }
        let at = "7".repeat(MAX_SPEAKER_LABEL_CHARS - 4);
        assert_eq!(live_speaker_label(&format!("S{at}")), Some(format!("Eux-{at}")));
        assert_eq!(live_speaker_label(&format!("S{at}")).unwrap().chars().count(), MAX_SPEAKER_LABEL_CHARS);
        assert_eq!(live_speaker_label(&format!("S{at}7")), None);
    }
}
