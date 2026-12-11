#![cfg(test)]
//! Agent driven by a test: each run hands over what was sent to it and waits for the answer.

use super::*;
use crate::core::Core;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use tokio::sync::oneshot;

static INSTALLED: LazyLock<Mutex<HashMap<String, Arc<FakeAdapter>>>> = LazyLock::new(Mutex::default);

pub(super) fn installed(id: &str) -> Option<Arc<dyn AgentAdapter>> {
    let adapter = INSTALLED.lock().unwrap().get(id)?.clone();
    Some(adapter)
}

/// A run waiting for its answer.
pub(crate) struct FakeRun {
    pub req: RunRequest,
    reply: oneshot::Sender<std::result::Result<RunResult, AgentError>>,
}

impl FakeRun {
    /// Answers the run, unless it was already cancelled.
    pub(crate) fn answer(self, text: &str) {
        let _cancelled = self.reply.send(Ok(RunResult { answer: text.into(), ..Default::default() }));
    }

    /// Answers the run with a session id the agent CLI chose itself (Codex, OpenCode…).
    pub(crate) fn answer_with_session(self, text: &str, session_id: &str) {
        let _cancelled = self.reply.send(Ok(RunResult { answer: text.into(), session_id: Some(session_id.into()), ..Default::default() }));
    }

    /// Ends the run with `err`, as the agent CLI would report it.
    pub(crate) fn fail(self, err: AgentError) {
        let _cancelled = self.reply.send(Err(err));
    }

    /// Whether Sténo stopped waiting for this run: its future was dropped (which, for a real
    /// agent CLI, kills the agent's process group) or it was cancelled.
    pub(crate) fn abandoned(&self) -> bool {
        self.reply.is_closed()
    }
}

/// The test's side of the agent.
pub(crate) struct FakeAgent {
    /// Agent id, as in the settings.
    pub id: String,
    adapter: Arc<FakeAdapter>,
    runs: mpsc::UnboundedReceiver<FakeRun>,
}

type Prepare = Box<dyn FnOnce() + Send>;

struct FakeAdapter {
    runs: mpsc::UnboundedSender<FakeRun>,
    /// Answers even after it was cancelled.
    deaf: bool,
    resume: bool,
    /// Reported as able to write files (`Capabilities::may_write_files`).
    may_write: AtomicBool,
    prepare: Mutex<Option<Prepare>>,
    /// What `detect` reports; installed by default.
    detection: Mutex<Option<Detection>>,
    /// How long `detect` takes (a CLI slow to start).
    detect_delay: Mutex<Duration>,
}

/// How a fake agent behaves.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Behaviour {
    pub deaf: bool,
    pub resume: bool,
}

impl FakeAgent {
    /// Makes a fake agent the default one of `core`.
    pub(crate) fn install(core: &Core) -> FakeAgent {
        FakeAgent::install_with(core, Behaviour { deaf: false, resume: true })
    }

    /// Same, but it answers even after it was cancelled.
    pub(crate) fn install_deaf(core: &Core) -> FakeAgent {
        FakeAgent::install_with(core, Behaviour { deaf: true, resume: true })
    }

    pub(crate) fn install_with(core: &Core, behaviour: Behaviour) -> FakeAgent {
        let agent = FakeAgent::new(behaviour);
        let mut s = core.settings();
        s.agent.provider = agent.id.clone();
        core.save_settings(s).unwrap();
        agent
    }

    /// Another agent, chosen by nothing yet.
    pub(crate) fn new(Behaviour { deaf, resume }: Behaviour) -> FakeAgent {
        let (tx, runs) = mpsc::unbounded_channel();
        let id = format!("fake-{}", uuid::Uuid::new_v4());
        let adapter = Arc::new(FakeAdapter {
            runs: tx,
            deaf,
            resume,
            may_write: AtomicBool::new(false),
            prepare: Mutex::default(),
            detection: Mutex::default(),
            detect_delay: Mutex::default(),
        });
        INSTALLED.lock().unwrap().insert(id.clone(), adapter.clone());
        FakeAgent { id, adapter, runs }
    }

    /// Acts while the next run is being prepared, before it reaches the agent.
    pub(crate) fn while_preparing(&self, action: impl FnOnce() + Send + 'static) {
        *self.adapter.prepare.lock().unwrap() = Some(Box::new(action));
    }

    /// How long the agent's detection takes from now on.
    pub(crate) fn set_detect_delay(&self, delay: Duration) {
        *self.adapter.detect_delay.lock().unwrap() = delay;
    }

    /// Whether the agent reports that it can write files, from now on (the D-008 warning).
    pub(crate) fn set_may_write_files(&self, on: bool) {
        self.adapter.may_write.store(on, Ordering::Relaxed);
    }

    /// The adapter, as `adapter_for` returns it.
    pub(crate) fn adapter(&self) -> Arc<dyn AgentAdapter> {
        self.adapter.clone()
    }

    /// What the agent's detection reports from now on (a CLI missing from the `PATH`, broken…).
    pub(crate) fn set_detection(&self, detection: Detection) {
        *self.adapter.detection.lock().unwrap() = Some(detection);
    }

    /// The next run, once it reached the agent.
    pub(crate) async fn run(&mut self) -> FakeRun {
        tokio::time::timeout(Duration::from_secs(10), self.runs.recv()).await.expect("no run reached the agent").unwrap()
    }

    /// Runs that reached the agent and were not looked at.
    pub(crate) fn pending(&mut self) -> usize {
        std::iter::from_fn(|| self.runs.try_recv().ok()).count()
    }
}

#[async_trait]
impl AgentAdapter for FakeAdapter {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn display_name(&self) -> &'static str {
        "Fake"
    }
    fn support(&self) -> Support {
        Support::Supported
    }
    async fn detect(&self) -> Detection {
        let delay = *self.detect_delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        let set = self.detection.lock().unwrap().clone();
        set.unwrap_or(Detection { installed: true, ..Default::default() })
    }
    fn api_keys(&self) -> ApiKeys {
        ApiKeys::Removed(&[])
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_session: self.resume,
            stream_json: true,
            read_only_files: true,
            tool_deny_list: true,
            extra_dirs: true,
            reads_any_file: false,
            may_write_files: self.may_write.load(Ordering::Relaxed),
        }
    }
    async fn list_mcp(&self) -> Result<Vec<McpServer>> {
        Ok(vec![])
    }
    async fn sync_instructions(&self, _: &Path, _: &Instructions) -> Result<()> {
        let action = self.prepare.lock().unwrap().take();
        if let Some(action) = action {
            action();
        }
        Ok(())
    }
    async fn apply_policy(&self, _: &ReadOnlyPolicy, _: &Path) -> Result<()> {
        Ok(())
    }
    async fn run(&self, req: RunRequest, _: mpsc::Sender<AgentEvent>, cancel: CancellationToken) -> Result<RunResult> {
        let (reply, answer) = oneshot::channel();
        self.runs.send(FakeRun { req, reply }).unwrap();
        tokio::select! {
            () = cancel.cancelled(), if !self.deaf => Err(AgentError::Cancelled.into()),
            answer = answer => Ok(answer??),
        }
    }
}
