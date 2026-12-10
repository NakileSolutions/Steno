//! Lancement d'un CLI d'agent : entrée standard, lecture ligne à ligne, délai et annulation.

use super::AgentError;
use anyhow::{Context, Result};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Upper bound on the stdout kept in [`ProcOutput::stdout`], and on a single stdout line.
pub(super) const STDOUT_MAX_BYTES: usize = 16 * 1024 * 1024;
/// Upper bound on the stdout passed to `on_line`, line by line, over a whole run: what a streaming
/// parser can be made to read (and keep) by a runaway agent. Beyond, lines are read and dropped.
pub(super) const STREAM_MAX_BYTES: usize = 8 * STDOUT_MAX_BYTES;
/// Bytes of stderr kept while draining it; enough for [`STDERR_TAIL_CHARS`] characters.
const STDERR_TAIL_BYTES: usize = 16 * 1024;
const STDERR_TAIL_CHARS: usize = 4000;
/// How long the process group gets to exit after SIGTERM before SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub(crate) struct ProcOutput {
    pub code: Option<i32>,
    pub stdout: String,
    /// Stdout went over `STDOUT_MAX_BYTES` in total: `stdout` only holds its first lines, but
    /// every line up to that size still reached `on_line`.
    pub stdout_truncated: bool,
    /// Stdout lines were lost, so neither `on_line` nor `stdout` saw them: a line longer than
    /// `STDOUT_MAX_BYTES` was dropped, stdout went over `STREAM_MAX_BYTES` in total, or reading
    /// stdout failed and the rest was never read.
    pub stdout_line_dropped: bool,
    pub stderr_tail: String,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl ProcOutput {
    pub(crate) fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out && !self.cancelled
    }

    /// `stdout` misses part of the output (see `stdout_truncated` and `stdout_line_dropped`).
    pub(crate) fn stdout_incomplete(&self) -> bool {
        self.stdout_truncated || self.stdout_line_dropped
    }

    /// The whole stdout, for adapters that parse it after the run. Fails when part of it is
    /// missing: parsing a partial output could return a wrong answer.
    pub(crate) fn complete_stdout(&self, agent: &'static str) -> Result<&str> {
        if self.stdout_incomplete() {
            return Err(AgentError::OutputTooLarge { agent }.into());
        }
        Ok(&self.stdout)
    }

    /// For adapters that parse stdout event by event in `on_line`: fails when a line was dropped,
    /// since the missing event may be the answer, a tool call or a denial.
    pub(crate) fn ensure_every_line_streamed(&self, agent: &'static str) -> Result<()> {
        if self.stdout_line_dropped {
            return Err(AgentError::OutputTooLarge { agent }.into());
        }
        Ok(())
    }

    /// Why the run failed: cancelled, timed out, or the exit code and the end of stderr, on a
    /// single line (`output::output_tail`). Never stdout: for every built-in agent it is a JSON
    /// stream or object, or the answer itself, which can hold transcript text; errors reported
    /// there are read by each adapter's parser.
    pub(crate) fn failure(&self, agent: &'static str) -> AgentError {
        self.failure_as(agent, false, AgentError::exited)
    }

    /// [`ProcOutput::failure`] of a command whose output Sténo cannot read (the custom command):
    /// never told apart as a lost session or an exhausted quota, and the end of stdout when
    /// stderr is empty (its output format is unknown).
    pub(crate) fn generic_failure(&self, agent: &'static str) -> AgentError {
        self.failure_as(agent, true, |agent, code, output| AgentError::Exited { agent, code, output })
    }

    fn failure_as(
        &self,
        agent: &'static str,
        stdout_fallback: bool,
        exited: fn(&'static str, Option<i32>, String) -> AgentError,
    ) -> AgentError {
        if self.cancelled {
            return AgentError::Cancelled;
        }
        if self.timed_out {
            return AgentError::TimedOut { agent };
        }
        let tail = self.stderr_tail.trim();
        let tail = if tail.is_empty() && stdout_fallback { self.stdout.trim() } else { tail };
        exited(agent, self.code, super::output::output_tail(tail))
    }
}

#[derive(Debug, Clone, Copy)]
enum GroupSignal {
    Term,
    Kill,
}

/// Sends `signal` to the process group led by the agent `pid`, which `run_streaming` creates
/// with `process_group(0)`, so it reaches the agent's descendants too. Only [`AgentGroup`] calls
/// it, and only while the agent is not reaped.
#[cfg(unix)]
#[expect(unsafe_code, reason = "killpg has no safe std equivalent for signalling a whole process group")]
fn kill_group(pid: Option<u32>, signal: GroupSignal) {
    // 0 and negative values have special meanings for killpg (our own group, every process), and
    // 1 is init: only a real child pid can name the agent's group.
    let Some(pgid) = pid.and_then(|p| libc::pid_t::try_from(p).ok()).filter(|&g| g > 1) else { return };
    let sig = match signal {
        GroupSignal::Term => libc::SIGTERM,
        GroupSignal::Kill => libc::SIGKILL,
    };
    // SAFETY: killpg takes no pointers and has no memory-safety preconditions. `pgid` is the pid of
    // a child spawned with `process_group(0)`, hence also the id of the group it leads, and is > 1.
    // The agent is not reaped yet (`AgentGroup` only signals before reaping, and checks for exit
    // with WNOWAIT), so its pid, and with it the group id, cannot have been reused. Failure is
    // ignored: ESRCH only means every member has already exited.
    unsafe {
        libc::killpg(pgid, sig);
    }
}

/// Windows has no process groups to signal: the agent's descendants are reached through its
/// `job::Job` instead (`AgentGroup::signal_group`).
#[cfg(not(unix))]
fn kill_group(_pid: Option<u32>, _signal: GroupSignal) {}

/// Windows: the agent and every process it starts belong to a Job Object created for the run,
/// which plays the part of the Unix process group. Terminating the job kills them all, and so
/// does closing its last handle (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), so none outlives the run
/// even when Sténo itself is killed. There is no SIGTERM for a console program without a
/// console: the job is terminated at once, timeout and cancellation included.
///
/// The agent is put in the job right after it starts: a process it started in between (in the
/// first microseconds, before Node.js or the CLI has even loaded) would escape it.
#[cfg(windows)]
mod job {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };

    #[derive(Debug)]
    pub(super) struct Job(OwnedHandle);

    impl Job {
        /// A new job that kills its processes when closed, holding the process `process`.
        #[expect(unsafe_code, reason = "Job Objects are Win32 calls that std has no API for")]
        pub(super) fn holding(process: RawHandle) -> std::io::Result<Job> {
            // SAFETY: null security attributes and a null name are allowed (default security, an
            // unnamed job). The call takes no other pointer and returns a new handle, or null.
            let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if raw.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: `raw` is a new, valid handle that nothing else owns: `OwnedHandle` closes it
            // once, when the job is dropped.
            let job = Job(unsafe { OwnedHandle::from_raw_handle(raw) });
            // SAFETY: the struct is made of integers only; all zeroes is a valid value (no limit).
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).map_err(std::io::Error::other)?;
            // SAFETY: the job handle is valid while `job` lives; `info` is a live value of the type
            // this information class takes, and `size` is its size. Windows only reads it.
            let set = unsafe {
                SetInformationJobObject(job.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const info).cast(), size)
            };
            if set == 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: the job handle is valid, and `process` is the handle of a child that is not
            // reaped yet (its `Child` is alive in the caller), hence a valid process handle.
            let assigned = unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), process) };
            if assigned == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(job)
        }

        /// Kills every process of the job (failure ignored: they may all be gone already).
        #[expect(unsafe_code, reason = "Job Objects are Win32 calls that std has no API for")]
        pub(super) fn terminate(&self) {
            // SAFETY: the job handle is valid while `self` lives; the call takes no pointer.
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }
    }
}

/// Whether the agent `pid` has exited, without reaping it, so it keeps holding its pid and the
/// id of its process group.
#[cfg(unix)]
#[expect(unsafe_code, reason = "waitid with WNOWAIT, to check for exit without reaping, has no safe std equivalent")]
fn exited_without_reaping(pid: u32) -> std::io::Result<bool> {
    // SAFETY: `siginfo_t` is a plain C struct of integers, raw pointers and unions of them; all
    // zeroes is a valid value for every field.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `info` is a live, writable `siginfo_t` for the whole call. WNOWAIT leaves the
        // child waitable (not reaped) and WNOHANG makes the call return at once.
        let rc = unsafe { libc::waitid(libc::P_PID, pid, &raw mut info, libc::WEXITED | libc::WNOWAIT | libc::WNOHANG) };
        if rc == 0 {
            break;
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    // With WNOHANG and no exited child, waitid writes nothing or a zero `si_signo` (Linux and
    // macOS), and `info` started zeroed; an exited child sets it to SIGCHLD.
    Ok(info.si_signo != 0)
}

/// Pause between two checks in [`AgentGroup::wait`].
const EXIT_POLL: Duration = Duration::from_millis(20);
/// How long the stderr reader may still run once the agent's group is gone.
const STDERR_DRAIN: Duration = Duration::from_secs(2);

/// What [`AgentGroup::wait`] waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitFor {
    /// The agent's exit.
    Agent,
    /// The agent's exit and the end of its stderr, which descendants usually inherit: after
    /// SIGTERM, they get the grace period too, not only the agent.
    AgentAndDescendants,
}

/// The running agent, its process group and its stderr reader, until the agent is reaped.
///
/// The group is only ever signalled while the agent is not reaped: the agent's pid then stays
/// allocated, so the group id cannot name another group. Every way out SIGKILLs what is left of
/// the group before reaping: [`AgentGroup::finish`] on a normal end, `Drop` when the
/// `run_streaming` future is dropped at any `.await` (`kill_on_drop` alone would only kill the
/// agent, not its descendants), so no descendant outlives the run.
#[must_use = "dropping an AgentGroup SIGKILLs the agent's whole process group"]
struct AgentGroup {
    child: Child,
    /// `None` once the group must no longer be signalled (see [`AgentGroup::wait`]).
    pid: Option<u32>,
    stderr_reader: Option<JoinHandle<String>>,
    /// Keeps reading stdout once `run_streaming` stops using it, so the agent never blocks on a
    /// full pipe while it shuts down.
    stdout_drain: Option<JoinHandle<()>>,
    group_killed: bool,
    /// Windows: the job holding the agent and its descendants (`None` if it could not be made:
    /// only the agent itself is then killed).
    #[cfg(windows)]
    job: Option<job::Job>,
}

impl AgentGroup {
    fn new(child: Child) -> Self {
        let pid = child.id();
        #[cfg(windows)]
        let job = match child.raw_handle().map(job::Job::holding) {
            Some(Ok(job)) => Some(job),
            Some(Err(e)) => {
                tracing::warn!(error = %e, "agent not in a job: its descendants may outlive it");
                None
            }
            None => None,
        };
        Self {
            child,
            pid,
            stderr_reader: None,
            stdout_drain: None,
            group_killed: false,
            #[cfg(windows)]
            job,
        }
    }

    /// Signals the agent's process group (Unix) or terminates its job (Windows).
    fn signal_group(&self, signal: GroupSignal) {
        kill_group(self.pid, signal);
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
    }

    fn drain_stdout(&mut self, mut stdout: impl AsyncBufRead + Unpin + Send + 'static) {
        self.stdout_drain = Some(tokio::spawn(async move {
            if let Err(e) = tokio::io::copy_buf(&mut stdout, &mut tokio::io::sink()).await {
                tracing::debug!(error = %e, "agent stdout closed with an error while shutting down");
            }
        }));
    }

    fn signal(&self, signal: GroupSignal) {
        if !self.group_killed {
            self.signal_group(signal);
        }
    }

    #[cfg(unix)]
    fn exited(&mut self) -> std::io::Result<bool> {
        match self.pid {
            Some(pid) => exited_without_reaping(pid),
            None => self.child.try_wait().map(|status| status.is_some()),
        }
    }

    #[cfg(not(unix))]
    fn exited(&mut self) -> std::io::Result<bool> {
        self.child.try_wait().map(|status| status.is_some())
    }

    fn stderr_closed(&self) -> bool {
        self.stderr_reader.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits up to `timeout` for `what`, without reaping the agent.
    async fn wait(&mut self, what: WaitFor, timeout: Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            match self.exited() {
                Ok(true) if what == WaitFor::Agent || self.stderr_closed() => return,
                Ok(_) if tokio::time::Instant::now() >= deadline => return,
                Ok(_) => tokio::time::sleep(EXIT_POLL).await,
                Err(e) => {
                    // Whether the agent was reaped is unknown, so its group id may already be
                    // free: stop signalling the group, `finish` still kills the agent itself.
                    tracing::warn!(error = %e, "cannot check whether the agent exited");
                    self.pid = None;
                    return;
                }
            }
        }
    }

    /// SIGKILLs what is left of the group (the agent too if it has not exited), once.
    fn kill_group_now(&mut self) {
        if self.group_killed {
            return;
        }
        self.signal_group(GroupSignal::Kill);
        self.group_killed = true;
        if let Err(e) = self.child.start_kill() {
            tracing::debug!(error = %e, "agent already reaped before SIGKILL");
        }
    }

    /// Kills what is left of the group, reaps the agent and returns its exit status with the
    /// stderr tail. Bounded so that a process stuck in the kernel cannot hang Sténo.
    async fn finish(mut self) -> (Option<ExitStatus>, String) {
        self.kill_group_now();
        let status = match tokio::time::timeout(KILL_GRACE, self.child.wait()).await {
            Ok(Ok(status)) => Some(status),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "cannot reap the agent");
                None
            }
            Err(_) => {
                tracing::warn!("agent not reaped after SIGKILL; left to kill_on_drop");
                None
            }
        };
        if let Some(drain) = &self.stdout_drain {
            drain.abort();
        }
        let stderr_tail = match self.stderr_reader.as_mut() {
            Some(reader) => match tokio::time::timeout(STDERR_DRAIN, reader).await {
                Ok(Ok(tail)) => tail,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "stderr reader failed");
                    String::new()
                }
                // A process outside the group (it called setsid) still holds stderr open: `Drop`
                // aborts the reader rather than leaking it.
                Err(_) => String::new(),
            },
            None => String::new(),
        };
        (status, stderr_tail)
    }
}

impl Drop for AgentGroup {
    fn drop(&mut self) {
        self.kill_group_now();
        if let Some(drain) = &self.stdout_drain {
            drain.abort();
        }
        if let Some(reader) = &self.stderr_reader {
            reader.abort();
        }
    }
}

/// Reads the next line into `line` without its `\n` or `\r\n`, keeping at most `max` bytes; the
/// rest of a longer line is read and dropped (`inbound::lines`). Returns `None` at end of stream,
/// otherwise whether the line was cut.
async fn read_line_bounded<R: AsyncBufRead + Unpin>(reader: &mut R, line: &mut Vec<u8>, max: usize) -> std::io::Result<Option<bool>> {
    Ok(crate::inbound::lines::next_line(reader, line, max).await?.map(|len| len > max))
}

/// Appends `chunk` to `tail`, keeping only the last `max` bytes (trimmed in batches).
fn push_tail(tail: &mut Vec<u8>, chunk: &[u8], max: usize) {
    tail.extend_from_slice(chunk);
    if tail.len() > 2 * max {
        tail.drain(..tail.len() - max);
    }
}

/// Last `max_chars` characters of `bytes`, which may start in the middle of a UTF-8 character.
fn tail_text(bytes: &[u8], max_bytes: usize, max_chars: usize) -> String {
    let mut start = bytes.len().saturating_sub(max_bytes);
    let max_skip = (start + 3).min(bytes.len());
    while start < max_skip && (bytes[start] & 0b1100_0000) == 0b1000_0000 {
        start += 1;
    }
    let s = String::from_utf8_lossy(&bytes[start..]);
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(max_chars)).collect()
}

/// Why `program` could not start. On Windows, a `.cmd` or `.bat` program (the shims npm
/// installs) runs through `cmd.exe`, and Rust refuses an argument that `cmd.exe` could misread
/// (`InvalidInput`) rather than risk it: say so, and that the native `.exe` avoids it
/// (`paths::resolve_program` already prefers it when both are installed). Prompts always go
/// through stdin, never as such an argument.
fn spawn_error(program: &std::ffi::OsStr, e: std::io::Error) -> anyhow::Error {
    if cfg!(windows) && e.kind() == std::io::ErrorKind::InvalidInput && is_batch_script(std::path::Path::new(program)) {
        let name = std::path::Path::new(program).file_name().unwrap_or(program).to_string_lossy().into_owned();
        return anyhow::Error::new(e).context(format!(
            "« {name} » est un script .cmd ou .bat (installé par npm) : Windows ne peut pas lui passer les arguments de Sténo sans risque ; installez la version native (.exe) de ce CLI"
        ));
    }
    anyhow::Error::new(e).context("impossible de lancer l'agent")
}

/// A `.cmd` or `.bat` file, which Windows runs through `cmd.exe`.
fn is_batch_script(program: &std::path::Path) -> bool {
    program.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("cmd") || x.eq_ignore_ascii_case("bat"))
}

/// Runs the command, writes `stdin_data` to it and calls `on_line` for each stdout line.
///
/// Both pipes are drained until the end so the agent never blocks on a full pipe, but memory is
/// bounded: stdout is kept up to `STDOUT_MAX_BYTES` (`stdout_truncated` beyond), a single
/// longer line is dropped without reaching `on_line` (`stdout_line_dropped`), so are the lines
/// past `STREAM_MAX_BYTES` in all, and only a tail of stderr is kept. A line that is not UTF-8
/// reaches `on_line` with its invalid bytes replaced by U+FFFD. Once stdout ends and the agent has exited (or after `KILL_GRACE`), what is
/// left of its process group is SIGKILLed, so none of its descendants outlives the run. On
/// timeout or cancellation the group gets SIGTERM first, and up to `KILL_GRACE` for the agent
/// to exit and for its stderr to close. Dropping the returned future SIGKILLs the group too.
/// On Windows the group is the agent's Job Object (module `job`), terminated at once instead.
pub(crate) async fn run_streaming(
    cmd: Command,
    stdin_data: Option<String>,
    timeout: Duration,
    cancel: CancellationToken,
    on_line: impl FnMut(&str) + Send,
) -> Result<ProcOutput> {
    run_with_stream_limit(cmd, stdin_data, timeout, cancel, on_line, STREAM_MAX_BYTES).await
}

/// [`run_streaming`], at most `stream_max` bytes of stdout passed to `on_line` in all.
async fn run_with_stream_limit(
    mut cmd: Command,
    stdin_data: Option<String>,
    timeout: Duration,
    cancel: CancellationToken,
    mut on_line: impl FnMut(&str) + Send,
    stream_max: usize,
) -> Result<ProcOutput> {
    cmd.stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return Err(spawn_error(cmd.as_std().get_program(), e)),
    };
    let mut agent = AgentGroup::new(child);
    if let Some(data) = stdin_data
        && let Some(mut stdin) = agent.child.stdin.take()
    {
        tokio::spawn(async move {
            let _ = stdin.write_all(data.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
    }
    let stdout = agent.child.stdout.take().context("stdout")?;
    let mut stderr = agent.child.stderr.take().context("stderr")?;
    agent.stderr_reader = Some(tokio::spawn(async move {
        let mut tail = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stderr.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => push_tail(&mut tail, &chunk[..n], STDERR_TAIL_BYTES),
            }
        }
        tail_text(&tail, STDERR_TAIL_BYTES, STDERR_TAIL_CHARS)
    }));
    let mut out = ProcOutput::default();
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut streamed = 0usize;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        tokio::select! {
            l = read_line_bounded(&mut reader, &mut line, STDOUT_MAX_BYTES) => match l {
                Ok(Some(false)) if streamed.saturating_add(line.len()) > stream_max => out.stdout_line_dropped = true,
                Ok(Some(false)) => {
                    streamed += line.len() + 1;
                    let text = String::from_utf8_lossy(&line);
                    on_line(&text);
                    if !out.stdout_truncated && out.stdout.len() + text.len() < STDOUT_MAX_BYTES {
                        out.stdout.push_str(&text);
                        out.stdout.push('\n');
                    } else {
                        out.stdout_truncated = true;
                    }
                }
                Ok(Some(true)) => out.stdout_line_dropped = true,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(error = %e, "cannot read the agent's stdout");
                    out.stdout_line_dropped = true;
                    break;
                }
            },
            _ = tokio::time::sleep_until(deadline) => {
                out.timed_out = true;
                break;
            }
            _ = cancel.cancelled() => {
                out.cancelled = true;
                break;
            }
        }
    }
    agent.drain_stdout(reader);
    if out.timed_out || out.cancelled {
        agent.signal(GroupSignal::Term);
        agent.wait(WaitFor::AgentAndDescendants, KILL_GRACE).await;
    } else {
        agent.wait(WaitFor::Agent, KILL_GRACE).await;
    }
    let (status, stderr_tail) = agent.finish().await;
    out.code = status.and_then(|s| s.code());
    out.stderr_tail = stderr_tail;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sortie_et_delai() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("cat; echo fin");
        let mut seen = vec![];
        let o =
            run_streaming(cmd, Some("bonjour\n".into()), Duration::from_secs(5), CancellationToken::new(), |l| seen.push(l.to_string()))
                .await
                .unwrap();
        assert!(o.success());
        assert_eq!(seen, vec!["bonjour", "fin"]);

        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("sleep 10");
        let o = run_streaming(cmd, None, Duration::from_millis(200), CancellationToken::new(), |_| {}).await.unwrap();
        assert!(o.timed_out);

        let tok = CancellationToken::new();
        let t2 = tok.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            t2.cancel();
        });
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("sleep 10");
        let o = run_streaming(cmd, None, Duration::from_secs(10), tok, |_| {}).await.unwrap();
        assert!(o.cancelled);
    }

    #[tokio::test]
    async fn read_line_bounded_cuts_long_lines_and_keeps_reading() {
        let mut input: &[u8] = b"abc\r\nlong line\n\nlast";
        let mut line = Vec::new();
        let mut lines = vec![];
        while let Some(cut) = read_line_bounded(&mut input, &mut line, 4).await.unwrap() {
            lines.push((String::from_utf8(line.clone()).unwrap(), cut));
        }
        let expected = [("abc", false), ("long", true), ("", false), ("last", false)];
        assert_eq!(lines, expected.map(|(l, cut)| (l.to_string(), cut)));
    }

    #[test]
    fn stderr_tail_is_bounded_and_starts_on_a_char_boundary() {
        let mut tail = Vec::new();
        for _ in 0..1000 {
            push_tail(&mut tail, "é".repeat(50).as_bytes(), 64);
            assert!(tail.len() <= 128);
        }
        let text = tail_text(&tail, 63, 1000);
        assert_eq!(text, "é".repeat(31), "the cut half character is skipped, not replaced");
        assert_eq!(tail_text(b"0123456789", 100, 4), "6789");
    }

    #[tokio::test]
    async fn noisy_stderr_is_drained_and_only_its_tail_kept() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("head -c 8000000 /dev/zero | tr '\\0' x >&2; echo >&2; echo 'final error line' >&2; echo done; exit 3");
        let mut seen = vec![];
        let o = run_streaming(cmd, None, Duration::from_secs(60), CancellationToken::new(), |l| seen.push(l.to_string())).await.unwrap();
        assert!(!o.timed_out);
        assert_eq!(o.code, Some(3));
        assert_eq!(seen, vec!["done"]);
        assert!(o.stderr_tail.ends_with("final error line\n"), "{:?}", o.stderr_tail.get(o.stderr_tail.len().saturating_sub(40)..));
        assert_eq!(o.stderr_tail.chars().count(), STDERR_TAIL_CHARS);
    }

    #[tokio::test]
    async fn runaway_stdout_is_drained_but_retention_is_bounded() {
        let mut cmd = Command::new("sh");
        let script = "head -c 20000000 /dev/zero | tr '\\0' a | fold -w 1000; echo; \
                      head -c 17000000 /dev/zero | tr '\\0' b; echo; echo end";
        cmd.arg("-c").arg(script);
        let (mut lines, mut last) = (0usize, String::new());
        let o = run_streaming(cmd, None, Duration::from_secs(120), CancellationToken::new(), |l| {
            lines += 1;
            last = l.to_string();
        })
        .await
        .unwrap();
        assert!(o.success());
        assert!(o.stdout_truncated);
        assert!(o.stdout_line_dropped);
        assert!(o.stdout.len() <= STDOUT_MAX_BYTES);
        assert!(o.stdout.lines().all(|l| l.len() == 1000), "only complete lines are kept");
        assert_eq!(lines, 20_000 + 1, "every line but the overlong one reaches on_line");
        assert_eq!(last, "end");
        assert!(o.complete_stdout("Agent").unwrap_err().to_string().contains("trop volumineuse"));
    }

    #[tokio::test]
    async fn overlong_line_is_reported_as_dropped() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("echo first; head -c 17000000 /dev/zero | tr '\\0' b; echo; echo end");
        let mut seen = vec![];
        let o = run_streaming(cmd, None, Duration::from_secs(60), CancellationToken::new(), |l| seen.push(l.to_string())).await.unwrap();
        assert!(o.success());
        assert_eq!(seen, vec!["first", "end"]);
        assert!(o.stdout_line_dropped);
        assert!(!o.stdout_truncated, "the lines that were kept fit");
        assert!(o.ensure_every_line_streamed("Agent").unwrap_err().to_string().contains("trop volumineuse"));
        assert!(o.complete_stdout("Agent").is_err());
    }

    #[tokio::test]
    async fn stdout_streamed_past_its_total_limit_is_dropped() {
        // 10 lines of 99 bytes (100 with their line break): the first 5 fit in 500 bytes.
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("for i in 0 1 2 3 4 5 6 7 8 9; do printf \"%099d\\n\" $i; done");
        let mut seen = vec![];
        let o = run_with_stream_limit(cmd, None, Duration::from_secs(30), CancellationToken::new(), |l| seen.push(l.to_string()), 500)
            .await
            .unwrap();
        assert!(o.success());
        assert_eq!(seen.len(), 5, "{seen:?}");
        assert!(seen.iter().all(|l| l.len() == 99));
        assert!(o.stdout_line_dropped, "a streaming parser must not trust what it saw");
        assert!(o.ensure_every_line_streamed("Agent").is_err());
        assert!(o.complete_stdout("Agent").is_err());
    }

    #[tokio::test]
    async fn hostile_lines_reach_on_line_as_text() {
        // Invalid UTF-8, NUL, escapes and a lone `\r` inside a line: one line each, never split.
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(r"printf 'a\377\376b\n\000\033[2Jc\r\nd\re\n'");
        let mut seen = vec![];
        let o = run_streaming(cmd, None, Duration::from_secs(30), CancellationToken::new(), |l| seen.push(l.to_string())).await.unwrap();
        assert!(o.success());
        assert_eq!(seen, ["a\u{fffd}\u{fffd}b", "\0\u{1b}[2Jc", "d\re"]);
        assert!(!o.stdout_incomplete());
    }

    #[test]
    fn the_failure_is_one_line_ending_with_the_cause() {
        let noisy = format!("{}\n\u{1b}[31mError:\u{1b}[0m not logged in\r\n", "progress\n".repeat(500));
        let out = ProcOutput { code: Some(1), stderr_tail: noisy, ..Default::default() };
        let AgentError::Exited { output, .. } = out.failure("Codex") else { panic!("an exit") };
        assert!(crate::inbound::text::is_single_line(&output), "{output:?}");
        assert!(output.starts_with('…') && output.ends_with("Error: [0m not logged in"), "{output:?}");
        assert_eq!(output.chars().count(), super::super::output::MESSAGE_MAX_CHARS + 1);
    }

    /// Made-up output: a JSON-stream agent fails with nothing on stderr. Its stdout holds events
    /// (with text from the transcript), never an error message for the user.
    #[test]
    fn a_failure_never_shows_the_stdout_of_an_agent() {
        let stdout = concat!(
            r#"{"type":"system","subtype":"init","session_id":"s-1"}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Nadia: the Orion budget moves to March"}]}}"#,
            "\n",
        );
        let out = ProcOutput { code: Some(1), stdout: stdout.into(), ..Default::default() };
        let message = out.failure("Codex").to_string();
        assert!(!message.contains("{\"type\"") && !message.contains("Orion"), "{message}");
        assert_eq!(message, "Codex a échoué (code 1) : aucun message d'erreur");
        // The custom command's output format is unknown: its stdout stays the fallback.
        let out = ProcOutput { code: Some(2), stdout: "line 1\nline 2\n".into(), ..Default::default() };
        assert_eq!(
            out.generic_failure("La commande personnalisée").to_string(),
            "La commande personnalisée a échoué (code 2) : line 1 line 2"
        );
    }

    #[test]
    fn only_a_dropped_line_breaks_streaming_parsers() {
        let truncated = ProcOutput { code: Some(0), stdout_truncated: true, ..Default::default() };
        assert!(truncated.ensure_every_line_streamed("Agent").is_ok(), "every line reached on_line");
        assert!(truncated.complete_stdout("Agent").is_err());
        let dropped = ProcOutput { code: Some(0), stdout_line_dropped: true, ..Default::default() };
        assert!(dropped.ensure_every_line_streamed("Agent").is_err());
        assert!(dropped.complete_stdout("Agent").is_err());
        let complete = ProcOutput { code: Some(0), stdout: "ok\n".into(), ..Default::default() };
        assert!(complete.ensure_every_line_streamed("Agent").is_ok());
        assert_eq!(complete.complete_stdout("Agent").unwrap(), "ok\n");
    }

    #[cfg(unix)]
    fn is_alive(pid: &str) -> bool {
        std::process::Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success()
    }

    /// Waits until `pid` is gone; an orphan killed by the group SIGKILL is reaped by init.
    #[cfg(unix)]
    async fn assert_dies(pid: &str) {
        let t = std::time::Instant::now();
        while is_alive(pid) {
            assert!(t.elapsed() < Duration::from_secs(10), "grandchild {pid} survived the group SIGKILL");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// A shell that starts a grandchild ignoring SIGTERM (its pid in `pidfile`, its stdout
    /// redirected as `grandchild_stdout` says), prints `ready` once the grandchild runs, then runs
    /// `then`.
    #[cfg(unix)]
    fn stubborn_grandchild(pidfile: &std::path::Path, grandchild_stdout: &str, then: &str) -> Command {
        let script = format!(
            r#"sh -c 'trap "" TERM; echo $$ > "{p}"; exec sleep 60' {grandchild_stdout} & while [ ! -s "{p}" ]; do sleep 0.05; done; echo ready; {then}"#,
            p = pidfile.display()
        );
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }

    #[test]
    fn a_refused_cmd_shim_says_to_install_the_native_cli() {
        for shim in [r"C:\Users\ines\AppData\Roaming\npm\made-up.cmd", "made-up.BAT"] {
            assert!(is_batch_script(std::path::Path::new(shim)), "{shim}");
        }
        for program in ["made-up.exe", "made-up", "/usr/bin/made-up", "made-up.cmd.exe"] {
            assert!(!is_batch_script(std::path::Path::new(program)), "{program}");
        }
        let refused = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "batch file arguments are invalid");
        let e = format!("{:#}", spawn_error(std::ffi::OsStr::new(r"C:\npm\made-up.cmd"), refused()));
        if cfg!(windows) {
            assert!(e.starts_with("« made-up.cmd » est un script .cmd ou .bat"), "{e}");
            assert!(crate::i18n_messages::localize("en", &e).starts_with("“made-up.cmd” is a .cmd or .bat script"), "{e}");
        } else {
            assert!(e.starts_with("impossible de lancer l'agent"), "{e}");
        }
        let missing = format!("{:#}", spawn_error(std::ffi::OsStr::new("made-up.cmd"), std::io::ErrorKind::NotFound.into()));
        assert!(missing.starts_with("impossible de lancer l'agent"), "{missing}");
    }

    /// Windows: a fake agent (PowerShell) starts a grandchild, prints `ready` and waits; on
    /// timeout its job is terminated, the grandchild with it.
    #[cfg(windows)]
    #[tokio::test]
    async fn windows_timeout_kills_the_agent_s_descendants() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let script = format!(
            "$p = Start-Process -FilePath ping.exe -ArgumentList '-n','120','127.0.0.1' -NoNewWindow -PassThru; \
             Set-Content -LiteralPath '{}' -Value $p.Id; Write-Output ready; Start-Sleep -Seconds 120",
            pidfile.display()
        );
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script]);
        let mut seen = vec![];
        let started = std::time::Instant::now();
        let o =
            run_streaming(cmd, None, Duration::from_secs(20), CancellationToken::new(), |l| seen.push(l.trim().to_string())).await.unwrap();
        assert!(o.timed_out);
        assert!(seen.iter().any(|l| l == "ready"), "the grandchild started before the timeout: {seen:?}");
        assert!(started.elapsed() < Duration::from_secs(20) + KILL_GRACE + STDERR_DRAIN, "{:?}", started.elapsed());
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        let t = std::time::Instant::now();
        while !crate::db::process_gone(&pid) {
            assert!(t.elapsed() < Duration::from_secs(10), "grandchild {pid} outlived the agent's job");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_kills_descendants_that_ignore_sigterm() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let cmd = stubborn_grandchild(&pidfile, "", "wait");
        let started = std::time::Instant::now();
        let mut seen = vec![];
        let o = run_streaming(cmd, None, Duration::from_secs(3), CancellationToken::new(), |l| seen.push(l.to_string())).await.unwrap();
        assert!(o.timed_out);
        assert_eq!(seen, vec!["ready"], "the grandchild started before the timeout");
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_secs(3) + KILL_GRACE, "the grandchild holds stderr: full grace, {elapsed:?}");
        assert!(elapsed < Duration::from_secs(3) + KILL_GRACE + STDERR_DRAIN, "{elapsed:?}");
        assert_dies(std::fs::read_to_string(&pidfile).unwrap().trim()).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn descendants_get_the_sigterm_grace_too() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("cleaned");
        let ready = dir.path().join("ready");
        // The grandchild's cleanup takes 0.5 s, long after the agent itself died of SIGTERM.
        let script = format!(
            r#"sh -c 'trap "sleep 0.5; echo done > \"{m}\"; exit 0" TERM; : > "{r}"; while :; do sleep 0.1; done' & while [ ! -e "{r}" ]; do sleep 0.05; done; wait"#,
            m = marker.display(),
            r = ready.display()
        );
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        let started = std::time::Instant::now();
        let o = run_streaming(cmd, None, Duration::from_secs(2), CancellationToken::new(), |_| {}).await.unwrap();
        assert!(o.timed_out);
        assert!(ready.exists(), "the grandchild started before the timeout");
        assert_eq!(std::fs::read_to_string(&marker).unwrap_or_default(), "done\n", "the grandchild ran its SIGTERM cleanup");
        assert!(started.elapsed() < Duration::from_secs(2) + KILL_GRACE, "it exited by itself: {:?}", started.elapsed());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdout_is_drained_while_the_agent_shuts_down() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("trap 'head -c 1000000 /dev/zero; exit 0' TERM; echo ready; while :; do sleep 0.1; done");
        let started = std::time::Instant::now();
        let o = run_streaming(cmd, None, Duration::from_millis(500), CancellationToken::new(), |_| {}).await.unwrap();
        assert!(o.timed_out);
        assert_eq!(o.code, Some(0), "exited by itself after writing 1 MB, not SIGKILLed");
        assert!(started.elapsed() < Duration::from_millis(500) + KILL_GRACE, "{:?}", started.elapsed());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn normal_exit_kills_descendants_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let cmd = stubborn_grandchild(&pidfile, ">/dev/null", "exit 0");
        let started = std::time::Instant::now();
        let o = run_streaming(cmd, None, Duration::from_secs(30), CancellationToken::new(), |_| {}).await.unwrap();
        assert!(o.success(), "{o:?}");
        assert!(started.elapsed() < STDERR_DRAIN, "stderr closed by the group SIGKILL, not abandoned: {:?}", started.elapsed());
        assert_dies(std::fs::read_to_string(&pidfile).unwrap().trim()).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_the_run_kills_descendants() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let cmd = stubborn_grandchild(&pidfile, "", "wait");
        let ready = std::sync::Arc::new(tokio::sync::Notify::new());
        let notify = ready.clone();
        let run = run_streaming(cmd, None, Duration::from_secs(60), CancellationToken::new(), move |l| {
            if l == "ready" {
                notify.notify_one();
            }
        });
        tokio::select! {
            _ = run => panic!("the run cannot end on its own within 60 s"),
            _ = ready.notified() => {}
        }
        assert_dies(std::fs::read_to_string(&pidfile).unwrap().trim()).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agent_ignoring_sigterm_is_killed_after_the_grace_period() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(r#"trap "" TERM; echo ready; while :; do sleep 1; done"#);
        let started = std::time::Instant::now();
        let o = run_streaming(cmd, None, Duration::from_millis(500), CancellationToken::new(), |_| {}).await.unwrap();
        assert!(o.timed_out);
        assert_eq!(o.code, None, "killed by a signal");
        let elapsed = started.elapsed();
        assert!(elapsed >= KILL_GRACE && elapsed < KILL_GRACE + Duration::from_secs(5), "{elapsed:?}");
    }
}
