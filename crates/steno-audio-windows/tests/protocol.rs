//! The binary in protocol mode, without models: startup messages, command errors, permissions,
//! devices, calendar, start and stop of an in-room capture, and a clean exit. Works with or
//! without audio devices (CI runners have none: the device lists are empty and the microphone
//! fails, which only produces recoverable errors).
#![cfg(test)]
#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_steno-audio-windows");

fn next_of(rx: &mpsc::Receiver<Value>, ty: &str, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(v) if v["type"] == ty => return v,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    panic!("no \"{ty}\" message");
}

/// A sidecar in protocol mode in an empty home folder, models never downloaded, once `ready`,
/// `permissions` and `devices` are received.
struct Sidecar {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Value>,
    first: Vec<Value>,
    _home: tempfile::TempDir,
}

impl Sidecar {
    fn start() -> Sidecar {
        let home = tempfile::tempdir().unwrap();
        let mut child = Command::new(BIN)
            .env("STENO_HOME", home.path())
            .env("STENO_MODELS_OFFLINE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let v: Value = serde_json::from_str(&line).expect("valid JSON line");
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        let first = ["ready", "permissions", "devices"].iter().map(|ty| next_of(&rx, ty, Duration::from_secs(10))).collect();
        Sidecar { child, stdin, rx, first, _home: home }
    }

    fn send(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    fn exit_within(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(st) = self.child.try_wait().unwrap() {
                return st;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                panic!("the sidecar is still running after {timeout:?}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn startup_commands_and_shutdown() {
    let mut s = Sidecar::start();
    assert_eq!(s.first[0]["asr"], "parakeet-tdt-v3");
    let perms = &s.first[1];
    for k in ["microphone", "system_audio", "accessibility", "calendar"] {
        assert!(["granted", "denied", "unknown"].contains(&perms[k].as_str().unwrap()), "{k}");
    }
    assert_eq!(perms["system_audio"], "granted");
    assert!(s.first[2]["inputs"].is_array() && s.first[2]["outputs"].is_array());

    s.send("not json");
    assert_eq!(next_of(&s.rx, "error", Duration::from_secs(5))["code"], "bad_command");
    s.send(r#"{"cmd":"watch","apps":[{"id":"slack","name":"Slack","bundles":["slack.exe"]}]}"#);
    s.send(r#"{"cmd":"stop"}"#);
    assert_eq!(next_of(&s.rx, "state", Duration::from_secs(5))["state"], "stopped");
    s.send(r#"{"cmd":"permissions"}"#);
    next_of(&s.rx, "permissions", Duration::from_secs(5));
    s.send(r#"{"cmd":"devices"}"#);
    next_of(&s.rx, "devices", Duration::from_secs(5));
    s.send(r#"{"cmd":"calendar_events","from":"2026-11-27T08:00:00+01:00","to":"2026-12-04T08:00:00+01:00"}"#);
    assert_eq!(next_of(&s.rx, "calendar", Duration::from_secs(5))["events"], serde_json::json!([]));
    s.send(r#"{"cmd":"shutdown"}"#);
    assert_eq!(s.exit_within(Duration::from_secs(10)).code(), Some(0));
}

/// The core crashed or was killed: the sidecar must not outlive it (holding the microphone).
#[test]
fn the_end_of_stdin_stops_the_sidecar() {
    let mut s = Sidecar::start();
    drop(s.stdin.take());
    assert_eq!(s.exit_within(Duration::from_secs(10)).code(), Some(0));
}

/// `listening` acknowledges `start`, and `stopped` comes once the session is drained, with no
/// segment after it.
#[test]
fn start_then_stop_reports_listening_then_stopped() {
    let mut s = Sidecar::start();
    s.send(r#"{"cmd":"start","room":true,"silence_ms":800,"keep_audio":false,"vocabulary":[]}"#);
    assert_eq!(next_of(&s.rx, "state", Duration::from_secs(10))["state"], "listening");
    s.send(r#"{"cmd":"stop"}"#);
    assert_eq!(next_of(&s.rx, "state", Duration::from_secs(15))["state"], "stopped");
    std::thread::sleep(Duration::from_millis(300));
    while let Ok(v) = s.rx.try_recv() {
        assert_ne!(v["type"], "segment", "a segment followed \"stopped\": {v}");
    }
    s.send(r#"{"cmd":"shutdown"}"#);
    assert!(s.exit_within(Duration::from_secs(10)).success());
}

#[test]
fn command_line_options() {
    let out = Command::new(BIN).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), env!("CARGO_PKG_VERSION"));
    let out = Command::new(BIN).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("STENO_TAP_MODE=global"));
    assert_eq!(Command::new(BIN).arg("--unknown").output().unwrap().status.code(), Some(64));
    let out = Command::new(BIN).args(["--list-audio-processes", "--apps", "fax"]).output().unwrap();
    assert_eq!(out.status.code(), Some(64));
}
