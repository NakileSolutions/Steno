//! Protocole et processus du sidecar audio (docs/contracts.md §2). The wire types live in
//! `steno-protocol`, shared with the Linux sidecar.

use anyhow::{Context, Result};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::mpsc;

pub use steno_protocol::{AudioDevice, AudioDevices, WatchApp};
pub(crate) use steno_protocol::{RetranscribeItem, RetranscribedItem, SidecarCommand, SidecarEvent, Turn};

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
        let mut child = crate::paths::async_command(program)
            .args(args)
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
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(ev) = parse_line(&line)
                    && tx.send(ev).is_err()
                {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // Journal du sidecar (« [steno-audio] INFO … ») recopié dans steno.log.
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
        });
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
}
