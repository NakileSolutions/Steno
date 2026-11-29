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
            tracing::warn!("ligne du sidecar illisible ({e}) : {line}");
            None
        }
    }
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
}
