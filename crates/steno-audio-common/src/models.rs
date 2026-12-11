//! Modèles de parole (sherpa-onnx, ONNX Runtime sur CPU) : emplacement, téléchargement,
//! chargement paresseux et partage entre les canaux.
//!
//! | Usage | Modèle | Taille |
//! |---|---|---|
//! | Transcription en direct | Parakeet TDT 0.6B v3 int8 (multilingue, FR inclus) | ≈ 490 Mo |
//! | VAD | Silero VAD | < 1 Mo |
//! | Retranscription de fin de réunion (langue imposée : fr, en, es, de) | Canary 180M Flash int8 | ≈ 150 Mo |
//! | Diarisation | pyannote segmentation 3.0 + 3D-Speaker ERes2Net | ≈ 45 Mo |
//!
//! Folder: `STENO_MODELS_DIR`, else `$STENO_HOME/models`, else `models` in Sténo's data folder
//! (`~/.local/share/Steno/models` on Linux, `%LOCALAPPDATA%\Steno\models` on Windows).
//! Les modèles sont téléchargés depuis les publications de sherpa-onnx sur GitHub
//! (`make install` les télécharge d'avance avec `--prefetch-models`) ; aucun audio ne sort.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use sherpa_onnx::{
    OfflineCanaryModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineTransducerModelConfig, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector,
};

const RELEASES: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";

pub const PARAKEET: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
pub const CANARY: &str = "sherpa-onnx-nemo-canary-180m-flash-en-es-de-fr-int8";
pub const SEGMENTATION: &str = "sherpa-onnx-pyannote-segmentation-3-0";
pub const EMBEDDING: &str = "3dspeaker_speech_eres2net_base_sv_zh-cn_3dspeaker_16k.onnx";
pub const SILERO: &str = "silero_vad.onnx";

/// Langues de la retranscription (Canary 180M Flash).
pub const FINAL_LANGUAGES: [&str; 4] = ["fr", "en", "es", "de"];

pub const ASR_NAME: &str = "parakeet-tdt-v3";

pub fn models_dir() -> PathBuf {
    if let Ok(d) = std::env::var("STENO_MODELS_DIR")
        && !d.is_empty()
    {
        return PathBuf::from(d);
    }
    if let Ok(h) = std::env::var("STENO_HOME")
        && !h.is_empty()
    {
        return PathBuf::from(h).join("models");
    }
    // The core's data folder (`steno_core::paths::data_dir`): on Windows the local
    // `%LOCALAPPDATA%`, not the roaming `%APPDATA%` that `dirs::data_dir()` names there (about
    // 700 MB of models must not follow a roaming profile to a server).
    let parent = if cfg!(windows) { dirs::data_local_dir() } else { dirs::data_dir() };
    parent.unwrap_or_else(|| PathBuf::from(".")).join("Steno").join("models")
}

/// Most threads one model uses.
const MAX_THREADS: usize = 4;

/// Threads per model: one per physical core this process may use, at most [`MAX_THREADS`].
fn threads() -> i32 {
    let logical = std::thread::available_parallelism().map(std::num::NonZero::get).unwrap_or(2);
    thread_count(logical, physical_cores())
}

/// `logical`: the logical processors this process may use; `physical`: the machine's cores, when
/// known. On hyperthreaded CPUs two threads on one core slow each other down: on 4-vCPU runners
/// (2 cores) Parakeet ran faster with 2 threads than with 4, on Windows and Linux alike, while
/// the 4-core ARM64 runner (no SMT) was faster with 4 (`docs/spikes.md`, S6).
fn thread_count(logical: usize, physical: Option<usize>) -> i32 {
    let n = physical.map_or(logical, |p| p.min(logical)).clamp(1, MAX_THREADS);
    i32::try_from(n).unwrap_or(1)
}

/// Physical cores: CPUs that share a core list the same siblings in sysfs.
#[cfg(target_os = "linux")]
fn physical_cores() -> Option<usize> {
    let entries = std::fs::read_dir("/sys/devices/system/cpu").ok()?;
    let siblings = entries.flatten().filter_map(|entry| {
        let name = entry.file_name();
        let number = name.to_str()?.strip_prefix("cpu")?;
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let topology = entry.path().join("topology");
        // `core_cpus_list` since Linux 5.6, `thread_siblings_list` before.
        std::fs::read_to_string(topology.join("core_cpus_list"))
            .or_else(|_| std::fs::read_to_string(topology.join("thread_siblings_list")))
            .ok()
    });
    count_cores(siblings)
}

/// The number of distinct sibling lists (one per physical core); `None` when there is none.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only used on Linux, tested everywhere"))]
fn count_cores(siblings: impl IntoIterator<Item = String>) -> Option<usize> {
    let cores: std::collections::HashSet<String> = siblings.into_iter().map(|s| s.trim().to_owned()).collect();
    (!cores.is_empty()).then_some(cores.len())
}

/// Physical cores of the processor group this process runs in.
#[cfg(windows)]
#[expect(unsafe_code, reason = "std has no way to count physical cores; GetLogicalProcessorInformation does")]
fn physical_cores() -> Option<usize> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformation, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
    };
    let entry = size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let mut bytes: u32 = 0;
    // SAFETY: a null buffer with a length of 0 only asks for the length needed, written to
    // `bytes` (valid for writes); the call fails with ERROR_INSUFFICIENT_BUFFER, as expected.
    unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut bytes) };
    let capacity = usize::try_from(bytes).ok()?.div_ceil(entry);
    if capacity == 0 {
        return None;
    }
    let mut infos: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> = Vec::with_capacity(capacity);
    let mut len = u32::try_from(capacity * entry).ok()?;
    // SAFETY: `infos` owns room for `capacity` entries, `len` bytes, and `len` is valid for
    // writes; the call writes at most `len` bytes and sets `len` to what it wrote.
    let ok = unsafe { GetLogicalProcessorInformation(infos.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return None;
    }
    let filled = (usize::try_from(len).ok()? / entry).min(capacity);
    // SAFETY: the call succeeded and initialized the first `len` bytes, `filled` whole entries
    // (plain data, no destructor), within the capacity.
    unsafe { infos.set_len(filled) };
    let cores = infos.iter().filter(|info| info.Relationship == RelationProcessorCore).count();
    (cores > 0).then_some(cores)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn physical_cores() -> Option<usize> {
    None
}

// MARK: - Téléchargement

#[derive(Debug, Clone, Copy)]
pub enum Asset {
    Parakeet,
    Silero,
    Canary,
    Segmentation,
    Embedding,
}

impl Asset {
    /// In the order `--prefetch-models` downloads them: the tiny voice detection model first, so a
    /// failure on a large one does not leave it missing.
    pub const ALL: [Asset; 5] = [Asset::Silero, Asset::Parakeet, Asset::Canary, Asset::Segmentation, Asset::Embedding];

    fn url(self) -> String {
        match self {
            Asset::Parakeet => format!("{RELEASES}/asr-models/{PARAKEET}.tar.bz2"),
            Asset::Silero => format!("{RELEASES}/asr-models/{SILERO}"),
            Asset::Canary => format!("{RELEASES}/asr-models/{CANARY}.tar.bz2"),
            Asset::Segmentation => format!("{RELEASES}/speaker-segmentation-models/{SEGMENTATION}.tar.bz2"),
            Asset::Embedding => format!("{RELEASES}/speaker-recongition-models/{EMBEDDING}"),
        }
    }

    fn target(self, dir: &Path) -> PathBuf {
        dir.join(match self {
            Asset::Parakeet => PARAKEET,
            Asset::Silero => SILERO,
            Asset::Canary => CANARY,
            Asset::Segmentation => SEGMENTATION,
            Asset::Embedding => EMBEDDING,
        })
    }

    /// SHA-256 of the file at [`Asset::url`], as published when this version was tested. The
    /// release tags of these models are not versioned (an asset can be replaced upstream): a
    /// download that does not match is refused, never installed.
    fn sha256(self) -> &'static str {
        match self {
            Asset::Parakeet => "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9",
            Asset::Silero => "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
            Asset::Canary => "7a38ed8b13f014ad632b09ff8d22e0c6f1359dd046af9235d281dfae841b9ab9",
            Asset::Segmentation => "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488",
            Asset::Embedding => "f1ee61be04000b50392a63442e5dd9feaea7e81dddd494d3647cf1c3d88a1498",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Asset::Parakeet => "Parakeet TDT v3 (transcription)",
            Asset::Silero => "Silero VAD",
            Asset::Canary => "Canary 180M Flash (retranscription)",
            Asset::Segmentation => "pyannote segmentation (diarisation)",
            Asset::Embedding => "3D-Speaker ERes2Net (diarisation)",
        }
    }

    pub fn present(self, dir: &Path) -> bool {
        let t = self.target(dir);
        match self {
            Asset::Parakeet => t.join("encoder.int8.onnx").is_file() && t.join("tokens.txt").is_file(),
            Asset::Canary => t.join("encoder.int8.onnx").is_file() && t.join("tokens.txt").is_file(),
            Asset::Segmentation => t.join("model.onnx").is_file(),
            Asset::Silero | Asset::Embedding => t.is_file(),
        }
    }
}

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

/// Télécharge le modèle s'il manque (un seul téléchargement à la fois).
pub fn ensure(asset: Asset) -> Result<()> {
    let dir = models_dir();
    if asset.present(&dir) {
        return Ok(());
    }
    if downloads_disabled(std::env::var_os("STENO_MODELS_OFFLINE").as_deref()) {
        bail!("{} missing, and model downloads are disabled (STENO_MODELS_OFFLINE=1)", asset.label());
    }
    let _guard = DOWNLOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if asset.present(&dir) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("création de {}", dir.display()))?;
    remove_stale_partials(&dir);
    let url = asset.url();
    crate::log::info(&format!("téléchargement de {} ({url})", asset.label()));
    let started = std::time::Instant::now();
    let agent = download_agent(READ_TIMEOUT).build();
    download(&agent, &url, asset.sha256(), &dir, &asset.target(&dir), asset.label())?;
    if !asset.present(&dir) {
        bail!("{} incomplet après téléchargement", asset.label());
    }
    crate::log::info(&format!("{} prêt ({:.0} s)", asset.label(), started.elapsed().as_secs_f64()));
    Ok(())
}

/// Pure decision (tested): `STENO_MODELS_OFFLINE=1` makes a missing model fail at once instead of
/// being downloaded (tests, machines without network access).
fn downloads_disabled(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// Longest wait for the server to accept the connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Longest silence accepted while downloading (no byte received). It bounds each read, not
/// the whole transfer: Parakeet (≈ 490 MB) takes many minutes on a slow connection, but a
/// connection that stalls without being closed (network cut, captive portal, a proxy that
/// stops forwarding) must fail instead of blocking transcription and `stop` forever.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The download client: HTTPS only (redirects included), proxy from the environment, bounded
/// connection and reads, and no overall timeout.
fn download_agent(read_timeout: Duration) -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().https_only(true).try_proxy_from_env(true).timeout_connect(CONNECT_TIMEOUT).timeout_read(read_timeout)
}

/// Downloads `url`, whose SHA-256 must be `sha256`, into `target` (a `.tar.bz2` archive is
/// extracted: it must hold a folder named like `target`), through a temporary folder in `dir`.
fn download(agent: &ureq::Agent, url: &str, sha256: &str, dir: &Path, target: &Path, label: &str) -> Result<()> {
    let resp = agent.get(url).call().map_err(|e| anyhow!("téléchargement de {label} impossible : {e}"))?;
    unpack(resp.into_reader(), url, sha256, dir, target, label)
}

/// Writes the body `reader` of `url` into `target`, as [`download`] describes. The body's SHA-256
/// is checked before anything is moved into place. The temporary folder is removed whatever
/// happens, so a cut, truncated or altered download leaves nothing behind.
fn unpack(reader: impl std::io::Read, url: &str, sha256: &str, dir: &Path, target: &Path, label: &str) -> Result<()> {
    let tmp = PartialDir::create_in(dir)?;
    let mut reader = HashingReader::new(reader);
    if url.ends_with(".tar.bz2") {
        let mut archive = tar::Archive::new(bzip2::read::BzDecoder::new(&mut reader));
        archive.unpack(&tmp.0).map_err(|e| read_error(e, label)).with_context(|| format!("extraction de {label}"))?;
        // The archive can end before the compressed stream does: the rest counts in the digest.
        std::io::copy(&mut archive.into_inner(), &mut std::io::sink()).map_err(|e| read_error(e, label))?;
        std::io::copy(&mut reader, &mut std::io::sink()).map_err(|e| read_error(e, label))?;
        check_sha256(&reader.hex_digest(), sha256, label)?;
        let name = target.file_name().with_context(|| format!("model path without a file name: {}", target.display()))?;
        let extracted = tmp.0.join(name);
        if !extracted.is_dir() {
            bail!("archive inattendue pour {label}");
        }
        if target.exists() {
            std::fs::remove_dir_all(target)?;
        }
        std::fs::rename(&extracted, target)?;
    } else {
        let file = tmp.0.join("download");
        let mut out = std::fs::File::create(&file)?;
        std::io::copy(&mut reader, &mut out).map_err(|e| read_error(e, label))?;
        check_sha256(&reader.hex_digest(), sha256, label)?;
        std::fs::rename(&file, target)?;
    }
    Ok(())
}

/// Refuses a download whose SHA-256 (`got`) is not the pinned one.
fn check_sha256(got: &str, expected: &str, label: &str) -> Result<()> {
    if !got.eq_ignore_ascii_case(expected) {
        bail!(
            "download of {label} refused: its SHA-256 ({got}) is not the expected one ({expected}); the file may have been replaced upstream"
        );
    }
    Ok(())
}

/// Reads through `inner`, hashing every byte read (SHA-256).
struct HashingReader<R> {
    inner: R,
    hasher: sha2::Sha256,
}

impl<R: std::io::Read> HashingReader<R> {
    fn new(inner: R) -> Self {
        HashingReader { inner, hasher: sha2::Digest::new() }
    }

    /// Lowercase hexadecimal SHA-256 of what was read so far.
    fn hex_digest(&self) -> String {
        sha2::Digest::finalize(self.hasher.clone()).iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl<R: std::io::Read> std::io::Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        sha2::Digest::update(&mut self.hasher, &buf[..n]);
        Ok(n)
    }
}

/// A read that timed out says so (the bare socket error reads "Resource temporarily unavailable").
fn read_error(e: std::io::Error, label: &str) -> anyhow::Error {
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            anyhow!("download of {label} stalled: no data received for {} s", READ_TIMEOUT.as_secs())
        }
        _ => anyhow::Error::new(e).context(format!("download of {label} interrupted")),
    }
}

/// Name prefix of the temporary download folders, followed by `<pid>-<ms>`.
const PARTIAL_PREFIX: &str = ".partiel-";

/// A temporary download folder in the models directory, removed when dropped. It holds public
/// models only and gets the models folder's own access: on Windows the access list inherited
/// from `%LOCALAPPDATA%` (the user, `SYSTEM` and the administrators).
struct PartialDir(PathBuf);

impl PartialDir {
    fn create_in(dir: &Path) -> Result<Self> {
        let p = dir.join(format!("{PARTIAL_PREFIX}{}-{}", std::process::id(), jiff::Timestamp::now().as_millisecond()));
        std::fs::create_dir_all(&p).with_context(|| format!("création de {}", p.display()))?;
        Ok(Self(p))
    }
}

impl Drop for PartialDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes the temporary download folders left in `dir` by this process or by one that has
/// ended (a crash, a kill during a download). Those of another running process may be a
/// download in progress (`--prefetch-models` next to the app): they stay. Called under
/// `DOWNLOAD_LOCK`, so none of this process's is in use.
fn remove_stale_partials(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(PARTIAL_PREFIX)) else { continue };
        let pid = rest.split('-').next().and_then(|p| p.parse::<u32>().ok());
        let running = pid.is_some_and(|p| p != std::process::id() && process_running(p));
        if !running {
            crate::log::info(&format!("removing an unfinished model download: {}", entry.path().display()));
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Whether a process with this id is running (Linux: `/proc`).
#[cfg(not(windows))]
fn process_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Windows: whether a process with this id is running. `true` whenever that is not certain (a
/// process of another user that cannot be opened): its folder may be a download in progress.
#[cfg(windows)]
#[expect(unsafe_code, reason = "std has no way to ask whether a pid exists; OpenProcess does")]
fn process_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: OpenProcess takes no pointers; it returns a new handle, or null on failure.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // No process has this id; any other failure (access denied) means one exists.
        return std::io::Error::last_os_error().raw_os_error() != i32::try_from(ERROR_INVALID_PARAMETER).ok();
    }
    let mut code: u32 = 0;
    // SAFETY: `handle` was just opened with the right to query the process, and `code` is valid
    // for writes. The handle is closed once, right after.
    let read = unsafe { GetExitCodeProcess(handle, &mut code) };
    // SAFETY: `handle` is open and owned here; it is not used after this call.
    unsafe { CloseHandle(handle) };
    // A process that has exited keeps its id while another program holds a handle to it.
    read == 0 || u32::try_from(STILL_ACTIVE).is_ok_and(|active| code == active)
}

/// `--prefetch-models` : tous les modèles (transcription, VAD, retranscription, diarisation).
pub fn prefetch() -> Result<()> {
    let dir = models_dir();
    println!("Modèles audio dans {}", dir.display());
    for a in Asset::ALL {
        if a.present(&dir) {
            println!("  ✓ {}", a.label());
            continue;
        }
        println!("  … {} (téléchargement)", a.label());
        ensure(a)?;
        println!("  ✓ {}", a.label());
    }
    // Vérifie que le modèle principal se charge.
    let started = std::time::Instant::now();
    let r = Recognizer::load()?;
    let _ = r.transcribe(&vec![0.0; 16_000]);
    println!("Modèle de transcription chargé et testé en {:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

fn s(p: PathBuf) -> Option<String> {
    Some(p.to_string_lossy().into_owned())
}

// MARK: - Transcription

/// What the recognizer heard in an utterance.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    /// The text, trimmed.
    pub text: String,
    /// The model's confidence in `text`, on the scale of the macOS pipeline (see
    /// [`token_confidence`]); `None` when the model gives no per-token score.
    pub confidence: Option<f32>,
}

/// The decoding behind a [`Recognizer`]: sherpa-onnx's Parakeet, or a stand-in in tests.
pub(crate) trait Decoder: Send + Sync {
    fn decode(&self, samples: &[f32]) -> Result<Transcript>;
}

/// Parakeet TDT v3 (transcription en direct, langue détectée par le modèle).
#[expect(missing_debug_implementations, reason = "wraps a sherpa-onnx handle, which has no Debug")]
pub struct Recognizer {
    decoder: Box<dyn Decoder>,
}

impl Recognizer {
    pub fn load() -> Result<Self> {
        ensure(Asset::Parakeet)?;
        let d = models_dir().join(PARAKEET);
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: s(d.join("encoder.int8.onnx")),
            decoder: s(d.join("decoder.int8.onnx")),
            joiner: s(d.join("joiner.int8.onnx")),
        };
        config.model_config.tokens = s(d.join("tokens.txt"));
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        let inner = OfflineRecognizer::create(&config)
            .ok_or_else(|| anyhow!("chargement de Parakeet impossible (fichiers dans {})", d.display()))?;
        Ok(Recognizer { decoder: Box::new(Parakeet { inner, lock: Mutex::new(()) }) })
    }

    /// The text of an utterance.
    pub fn transcribe(&self, samples: &[f32]) -> Result<String> {
        Ok(self.transcribe_scored(samples)?.text)
    }

    /// The text of an utterance, with the confidence the false-sentence filter judges it by.
    pub fn transcribe_scored(&self, samples: &[f32]) -> Result<Transcript> {
        self.decoder.decode(samples)
    }

    /// A recognizer that decodes with `decoder` (tests of the pipeline, without a model).
    #[cfg(test)]
    pub(crate) fn with_decoder(decoder: impl Decoder + 'static) -> Self {
        Recognizer { decoder: Box::new(decoder) }
    }
}

/// Parakeet on sherpa-onnx.
struct Parakeet {
    inner: OfflineRecognizer,
    lock: Mutex<()>,
}

impl Decoder for Parakeet {
    fn decode(&self, samples: &[f32]) -> Result<Transcript> {
        // Parakeet tolère mal les énoncés très courts : on complète par du silence jusqu'à 1 s.
        let mut audio = samples.to_vec();
        if audio.len() < 16_000 {
            audio.resize(16_000, 0.0);
        }
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let stream = self.inner.create_stream();
        stream.accept_waveform(16_000, &audio);
        self.inner.decode(&stream);
        let r = stream.get_result().ok_or_else(|| anyhow!("aucun résultat du modèle"))?;
        let confidence = token_confidence(&r.ys_log_probs, r.tokens.len());
        Ok(Transcript { text: r.text.trim().to_string(), confidence })
    }
}

/// Confidence of a transcription on the scale of the macOS pipeline: the mean probability of its
/// tokens, clamped to [0.1, 1.0] like FluidAudio's `ASRResult.confidence` (which
/// `ChannelPipeline.swift` passes to the false-sentence filter). sherpa-onnx gives the
/// log-probability of each emitted token (`ys_log_probs`: the log-softmax over the vocabulary at
/// the token the greedy search chose, durations excluded), so `exp` recovers the probability
/// FluidAudio averages. The arithmetic mean is kept on purpose: `exp` of the mean log-probability
/// (the geometric mean, the form sherpa-onnx's documentation suggests) is always lower, and would
/// move the thresholds of the filter (0.35 for short sentences, 0.8 for interjections).
/// `None` when the decoder gave no score, or not one per token.
pub fn token_confidence(log_probs: &[f32], tokens: usize) -> Option<f32> {
    if log_probs.is_empty() || log_probs.len() != tokens {
        return None;
    }
    let mean = log_probs.iter().map(|p| p.exp()).sum::<f32>() / log_probs.len() as f32;
    mean.is_finite().then(|| mean.clamp(0.1, 1.0))
}

/// Canary 180M Flash : retranscription à langue imposée (jamais gardé en mémoire).
#[expect(missing_debug_implementations, reason = "wraps a sherpa-onnx handle, which has no Debug")]
pub struct FinalRecognizer {
    inner: OfflineRecognizer,
    pub name: String,
}

impl FinalRecognizer {
    pub fn load(language: &str) -> Result<Self> {
        if !FINAL_LANGUAGES.contains(&language) {
            bail!("langue non prise en charge par Canary 180M Flash : {language} (fr, en, es, de)");
        }
        ensure(Asset::Canary)?;
        let d = models_dir().join(CANARY);
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.canary = OfflineCanaryModelConfig {
            encoder: s(d.join("encoder.int8.onnx")),
            decoder: s(d.join("decoder.int8.onnx")),
            src_lang: Some(language.into()),
            tgt_lang: Some(language.into()),
            use_pnc: true,
        };
        config.model_config.tokens = s(d.join("tokens.txt"));
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        let inner =
            OfflineRecognizer::create(&config).ok_or_else(|| anyhow!("chargement de Canary impossible (fichiers dans {})", d.display()))?;
        Ok(FinalRecognizer { inner, name: format!("canary-180m-flash-{language}") })
    }

    pub fn transcribe(&self, samples: &[f32]) -> Result<String> {
        let stream = self.inner.create_stream();
        stream.accept_waveform(16_000, samples);
        self.inner.decode(&stream);
        Ok(stream.get_result().ok_or_else(|| anyhow!("aucun résultat du modèle"))?.text.trim().to_string())
    }
}

// MARK: - VAD

/// Silero (par canal, à état). `detected()` après chaque trame de 512 échantillons donne
/// l'état parole / silence, avec une hystérésis courte : le découpage en énoncés reste celui
/// du segmenteur (`silence_ms`), comme sur macOS.
#[expect(missing_debug_implementations, reason = "wraps a sherpa-onnx handle, which has no Debug")]
pub struct SileroVad {
    vad: VoiceActivityDetector,
}

pub const VAD_FRAME: usize = 512;

impl SileroVad {
    /// Loads the model in `dir`. Never downloads it ([`fetch_vad_model`] does).
    fn load(dir: &Path) -> Result<Self> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: s(dir.join(SILERO)),
                threshold: 0.5,
                min_silence_duration: 0.1,
                min_speech_duration: 0.05,
                window_size: i32::try_from(VAD_FRAME)?,
                max_speech_duration: 600.0,
            },
            sample_rate: 16_000,
            num_threads: 1,
            provider: Some("cpu".into()),
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&config, 30.0).ok_or_else(|| anyhow!("chargement de Silero VAD impossible"))?;
        Ok(SileroVad { vad })
    }

    pub fn probability(&mut self, frame: &[f32]) -> f32 {
        self.vad.accept_waveform(frame);
        // Les segments que la VAD accumule ne servent pas : on les jette.
        while !self.vad.is_empty() {
            self.vad.pop();
        }
        if self.vad.detected() { 1.0 } else { 0.0 }
    }
}

// MARK: - Diarisation

pub fn diarize(samples: &[f32]) -> Result<Vec<crate::post::RawSpeakerTurn>> {
    ensure(Asset::Segmentation)?;
    ensure(Asset::Embedding)?;
    let dir = models_dir();
    let mut config = OfflineSpeakerDiarizationConfig::default();
    config.segmentation.pyannote.model = s(dir.join(SEGMENTATION).join("model.onnx"));
    config.segmentation.num_threads = threads();
    config.embedding.model = s(dir.join(EMBEDDING));
    config.embedding.num_threads = threads();
    config.clustering.num_clusters = -1;
    config.clustering.threshold = 0.5;
    let sd = OfflineSpeakerDiarization::create(&config).ok_or_else(|| anyhow!("chargement des modèles de diarisation impossible"))?;
    let result = sd.process(samples).ok_or_else(|| anyhow!("diarisation impossible"))?;
    Ok(result
        .sort_by_start_time()
        .into_iter()
        .map(|s| crate::post::RawSpeakerTurn { speaker: s.speaker, start: s.start as f64, end: s.end as f64 })
        .collect())
}

// MARK: - Partage

/// Charge le modèle de transcription une seule fois, à la demande, et le partage entre les canaux.
#[derive(Clone)]
#[expect(missing_debug_implementations, reason = "holds a sherpa-onnx recognizer, which has no Debug")]
pub struct SpeechModels {
    inner: Arc<Mutex<ModelsState>>,
    /// Loads the recognizer ([`Recognizer::load`]; another function in tests).
    loader: fn() -> Result<Recognizer>,
    /// Downloads the voice detection model if missing ([`fetch_vad_model`]; nothing in tests).
    fetch_vad: fn(),
}

impl Default for SpeechModels {
    fn default() -> Self {
        Self { fetch_vad: fetch_vad_model, ..Self::with_loader(Recognizer::load) }
    }
}

/// Downloads the voice detection model if it is missing. On the model loading thread, never on a
/// capture thread: it waits for any download in progress.
pub fn fetch_vad_model() {
    if let Err(e) = ensure(Asset::Silero) {
        crate::log::warn(&format!("voice detection model not downloaded ({e:#}): energy-based detection meanwhile"));
    }
}

#[derive(Default)]
struct ModelsState {
    recognizer: Option<Arc<Recognizer>>,
    loading: bool,
    /// The load in progress downloads the model first (minutes, or a stalled connection).
    downloading: bool,
    /// `stop` came during that download: callers no longer wait for it.
    waits_interrupted: bool,
    failed: Option<String>,
    failure_reported: bool,
}

/// What a caller gets when `stop` released it while the model was still downloading.
const STILL_DOWNLOADING: &str = "the transcription model is still downloading";

impl SpeechModels {
    pub(crate) fn with_loader(loader: fn() -> Result<Recognizer>) -> Self {
        Self { inner: Arc::default(), loader, fetch_vad: || {} }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ModelsState> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The recognizer (starts loading it if needed, then waits for it). `Err` if unavailable;
    /// the second element is `true` the first time the failure is reported.
    pub fn recognizer(&self) -> Result<Arc<Recognizer>, (String, bool)> {
        loop {
            {
                let mut st = self.state();
                if let Some(r) = &st.recognizer {
                    return Ok(r.clone());
                }
                if let Some(e) = st.failed.clone() {
                    let first = !st.failure_reported;
                    st.failure_reported = true;
                    return Err((e, first));
                }
                if st.waits_interrupted {
                    return Err((STILL_DOWNLOADING.into(), false));
                }
                if !st.loading {
                    self.start_loading(&mut st);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Loads on a thread of its own: callers only wait, so `interrupt_waits` can release them.
    fn start_loading(&self, st: &mut ModelsState) {
        st.loading = true;
        st.downloading = !Asset::Parakeet.present(&models_dir());
        let me = self.clone();
        if let Err(e) = std::thread::Builder::new().name("steno.models.load".into()).spawn(move || me.load()) {
            st.loading = false;
            st.failed = Some(format!("model loading thread: {e}"));
        }
    }

    fn load(&self) {
        // The voice detection model is tiny: it comes before a download of minutes. When the
        // transcription model is already there, it comes after, so as not to delay transcription.
        let downloading = self.state().downloading;
        if downloading {
            (self.fetch_vad)();
        }
        self.load_recognizer();
        if !downloading {
            (self.fetch_vad)();
        }
    }

    fn load_recognizer(&self) {
        let started = std::time::Instant::now();
        let result = (self.loader)();
        let mut st = self.state();
        // The session that wanted the model ended during its download: it is on disk now, but
        // memory goes back to the idle level (the next session loads it in a few seconds).
        let keep = !st.waits_interrupted;
        st.loading = false;
        st.downloading = false;
        st.waits_interrupted = false;
        match result {
            Ok(r) => {
                crate::log::info(&format!("modèle ASR {ASR_NAME} prêt en {:.1} s", started.elapsed().as_secs_f64()));
                if keep {
                    st.recognizer = Some(Arc::new(r));
                }
            }
            Err(e) => {
                let msg = format!("{e:#}");
                crate::log::error(&format!("modèle ASR indisponible : {msg}"));
                // Not marked reported: the first caller to see it sends the error.
                st.failed = Some(msg);
            }
        }
    }

    /// Starts loading in the background. Called when listening starts: callers wait for the
    /// model again, even if the previous session's `stop` interrupted their wait.
    pub fn preload(&self) {
        let mut st = self.state();
        st.waits_interrupted = false;
        if st.recognizer.is_none() && st.failed.is_none() && !st.loading {
            self.start_loading(&mut st);
        }
    }

    /// `stop` while the model is downloading: the callers waiting for it give up (the utterances
    /// they hold are not transcribed), so the end of the session does not wait for the download.
    /// The download goes on in the background for the next session. A model loading from disk
    /// (a few seconds) is still waited for.
    pub fn interrupt_waits(&self) {
        let mut st = self.state();
        if st.loading && st.downloading && !st.waits_interrupted {
            st.waits_interrupted = true;
            crate::log::warn("stop during the transcription model download: utterances waiting for it are dropped");
        }
    }

    /// The recognizer for a wake-word test outside a session: like `start`, a new test tries
    /// again a model that failed to load earlier (no network at the first download), instead
    /// of failing at once with the cached error until a meeting is started.
    pub fn recognizer_for_wake_test(&self) -> Result<Arc<Recognizer>, (String, bool)> {
        self.retry_if_failed();
        self.recognizer()
    }

    /// Après un échec (ex. pas de réseau au premier téléchargement), permet de réessayer.
    pub fn retry_if_failed(&self) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.failed.is_some() {
            st.failed = None;
            st.failure_reported = false;
        }
    }

    /// Libère le modèle (fin d'écoute) : la mémoire revient au niveau de repos.
    pub fn unload(&self) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !st.loading {
            st.recognizer = None;
        }
    }
}

/// A channel's voice detection: Silero when its model is there, energy otherwise
/// (`STENO_VAD=energy` to force it). It lives on the thread that also writes the meeting's WAV, so
/// nothing here downloads or waits for a download.
#[expect(missing_debug_implementations, reason = "may hold a sherpa-onnx voice detector, which has no Debug")]
pub enum ChannelVad {
    Silero(SileroVad),
    Energy {
        vad: crate::segmenter::EnergyVad,
        /// The folder Silero is expected in, while its model is missing.
        waiting_in: Option<PathBuf>,
    },
}

impl ChannelVad {
    pub fn make() -> ChannelVad {
        if std::env::var("STENO_VAD").as_deref() == Ok("energy") {
            return ChannelVad::Energy { vad: Default::default(), waiting_in: None };
        }
        Self::make_in(models_dir())
    }

    fn make_in(dir: PathBuf) -> ChannelVad {
        if !Asset::Silero.present(&dir) {
            crate::log::warn("VAD Silero model missing: energy-based detection until it is downloaded");
            return ChannelVad::Energy { vad: Default::default(), waiting_in: Some(dir) };
        }
        match SileroVad::load(&dir) {
            Ok(v) => ChannelVad::Silero(v),
            Err(e) => {
                crate::log::warn(&format!("VAD Silero indisponible ({e:#}) : repli sur la VAD énergie"));
                ChannelVad::Energy { vad: Default::default(), waiting_in: None }
            }
        }
    }

    /// Switches to Silero once its model has been downloaded. `true` when it just did.
    pub fn take_up_silero(&mut self) -> bool {
        let ChannelVad::Energy { waiting_in: Some(dir), .. } = self else { return false };
        if !Asset::Silero.present(dir) {
            return false;
        }
        // Tried once: a model that does not load leaves the energy detection in place.
        *self = Self::make_in(std::mem::take(dir));
        matches!(self, ChannelVad::Silero(_))
    }

    pub fn name(&self) -> &'static str {
        match self {
            ChannelVad::Silero(_) => "silero",
            ChannelVad::Energy { .. } => "energy",
        }
    }

    pub fn probability(&mut self, frame: &[f32]) -> f32 {
        match self {
            ChannelVad::Silero(v) => v.probability(frame),
            ChannelVad::Energy { vad, .. } => vad.probability(frame),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confidence_is_the_mean_token_probability_as_on_macos() {
        // Probabilities 0.9 and 0.1: their arithmetic mean (0.5, what FluidAudio averages), not
        // the geometric mean (0.3) that exp(mean of the log-probabilities) would give.
        let c = token_confidence(&[0.9f32.ln(), 0.1f32.ln()], 2).expect("two scores");
        assert!((c - 0.5).abs() < 1e-5, "{c}");
    }

    #[test]
    fn the_confidence_stays_on_the_macos_scale() {
        assert_eq!(token_confidence(&[0.0], 1), Some(1.0));
        // FluidAudio never reports below 0.1.
        assert_eq!(token_confidence(&[0.01f32.ln()], 1), Some(0.1));
    }

    /// The binding parses the result the C library writes. Its 2.0.3 version dropped
    /// `ys_log_probs`: a downgrade shows up here as a missing score.
    #[test]
    fn the_binding_keeps_the_token_scores_of_a_result() {
        let json = r#"{"lang": "", "lang_probs": [], "text": " Hello", "timestamps": [0.24, 0.40], "durations": [0.08, 0.16], "tokens": [" Hel", "lo"], "ys_log_probs": [-0.010050, -0.105361], "words": []}"#;
        let result: sherpa_onnx::OfflineRecognizerResult = serde_json::from_str(json).expect("a sherpa-onnx result");
        assert_eq!(result.ys_log_probs, [-0.010050, -0.105361]);
        // exp(-0.01) = 0.99 and exp(-0.105) = 0.9: their mean.
        let c = token_confidence(&result.ys_log_probs, result.tokens.len()).expect("one score per token");
        assert!((c - 0.945).abs() < 1e-3, "{c}");
    }

    #[test]
    fn no_per_token_score_means_no_confidence() {
        assert_eq!(token_confidence(&[], 0), None);
        // One score per token, or none: a mismatch is not guessed at.
        assert_eq!(token_confidence(&[0.0], 2), None);
        assert_eq!(token_confidence(&[f32::NAN], 1), None);
    }

    #[test]
    fn model_downloads_can_be_disabled() {
        assert!(downloads_disabled(Some(std::ffi::OsStr::new("1"))));
        assert!(!downloads_disabled(Some(std::ffi::OsStr::new("0"))));
        assert!(!downloads_disabled(Some(std::ffi::OsStr::new(""))));
        assert!(!downloads_disabled(None));
    }
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    /// A server that accepts one request, sends the headers and the start of the body, then
    /// stays silent with the connection open (a network cut without a reset).
    fn stalling_server() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/silero_vad.onnx", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n").unwrap();
            stream.write_all(&[0u8; 1000]).unwrap();
            stream.flush().unwrap();
            // Stays silent with the connection open until the client gives up and closes it.
            while std::io::Read::read(&mut stream, &mut request).is_ok_and(|n| n > 0) {}
        });
        (url, server)
    }

    #[test]
    fn stalled_download_fails_after_the_read_timeout() {
        let (url, server) = stalling_server();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(SILERO);
        // The production client, without the sandbox's proxy (ureq 2 ignores NO_PROXY), and
        // allowed to reach this local server, which has no certificate.
        let agent = download_agent(Duration::from_millis(300)).https_only(false).try_proxy_from_env(false).build();
        let (tx, rx) = std::sync::mpsc::channel();
        let (d, t) = (dir.path().to_path_buf(), target.clone());
        let started = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(download(&agent, &url, Asset::Silero.sha256(), &d, &t, "Silero VAD"));
        });
        let result = rx.recv_timeout(Duration::from_secs(4)).expect("the stalled download must end on its own");
        let err = format!("{:#}", result.expect_err("a stalled download is an error"));
        assert!(err.contains("stalled"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        assert!(!target.exists());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
        server.join().unwrap();
    }

    /// Names of the temporary download folders left in `dir`.
    #[test]
    fn the_download_client_never_sends_a_plain_http_request() {
        let agent = download_agent(READ_TIMEOUT).try_proxy_from_env(false).build();
        let error = agent.get("http://127.0.0.1:9/silero_vad.onnx").call().expect_err("plain http is refused");
        assert_eq!(error.kind(), ureq::ErrorKind::InsecureRequestHttpsOnly, "{error}");
    }

    fn partial_dirs(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with(PARTIAL_PREFIX))
            .collect()
    }

    /// A `.tar.bz2` archive holding `folder/tokens.txt` with `size` bytes.
    fn model_archive(folder: &str, size: usize) -> Vec<u8> {
        let mut builder = tar::Builder::new(bzip2::write::BzEncoder::new(vec![], bzip2::Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_size(size as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, format!("{folder}/tokens.txt"), &vec![b'a'; size][..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn a_truncated_archive_leaves_no_partial_folder() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("modele");
        let archive = model_archive("modele", 200_000);
        let truncated = &archive[..archive.len() / 2];
        let err =
            unpack(truncated, "https://exemple.org/modele.tar.bz2", &sha256_hex(truncated), dir.path(), &target, "Modèle").unwrap_err();
        assert!(format!("{err:#}").contains("Modèle"), "{err:#}");
        assert!(!target.exists());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
        // An archive without the expected folder fails the same way, and leaves nothing behind.
        let other = model_archive("autre", 10);
        assert!(unpack(&other[..], "https://exemple.org/modele.tar.bz2", &sha256_hex(&other), dir.path(), &target, "Modèle").is_err());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
        // A complete archive is moved into place.
        unpack(&archive[..], "https://exemple.org/modele.tar.bz2", &sha256_hex(&archive), dir.path(), &target, "Modèle").unwrap();
        assert!(target.join("tokens.txt").is_file());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut r = HashingReader::new(bytes);
        std::io::copy(&mut r, &mut std::io::sink()).unwrap();
        r.hex_digest()
    }

    #[test]
    fn the_hashing_reader_gives_the_sha256_of_what_it_read() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn every_model_has_a_pinned_sha256() {
        for a in Asset::ALL {
            let d = a.sha256();
            assert!(d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{a:?}: {d}");
        }
    }

    #[test]
    fn a_download_that_differs_by_one_byte_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        // A plain file: one byte changed.
        let target = dir.path().join("vad.onnx");
        let expected = sha256_hex(b"weights v1");
        let err = unpack(&b"weights v2"[..], "https://exemple.org/vad.onnx", &expected, dir.path(), &target, "VAD").unwrap_err();
        assert!(format!("{err:#}").contains("SHA-256"), "{err:#}");
        assert!(!target.exists());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
        unpack(&b"weights v1"[..], "https://exemple.org/vad.onnx", &expected, dir.path(), &target, "VAD").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"weights v1");
        // An archive that extracts fine but is not the pinned one.
        let target = dir.path().join("modele");
        let archive = model_archive("modele", 1_000);
        let mut other = archive.clone();
        other.push(0);
        let err =
            unpack(&other[..], "https://exemple.org/modele.tar.bz2", &sha256_hex(&archive), dir.path(), &target, "Modèle").unwrap_err();
        assert!(format!("{err:#}").contains("SHA-256"), "{err:#}");
        assert!(!target.exists());
        assert_eq!(partial_dirs(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn stale_partial_folders_of_ended_processes_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        // A process id above the kernel's limit (pid_max ≤ 2^22) is never running.
        let stale = dir.path().join(format!("{PARTIAL_PREFIX}99999999-1"));
        let mine = dir.path().join(format!("{PARTIAL_PREFIX}{}-1", std::process::id()));
        // Another running process: its folder may be a download in progress.
        let mut other = running_process();
        let live = dir.path().join(format!("{PARTIAL_PREFIX}{}-1", other.id()));
        for d in [&stale, &mine, &live] {
            std::fs::create_dir_all(d.join("sous-dossier")).unwrap();
        }
        std::fs::write(dir.path().join("silero_vad.onnx"), b"model").unwrap();
        remove_stale_partials(dir.path());
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(partial_dirs(dir.path()), vec![live.file_name().unwrap().to_string_lossy().into_owned()]);
        assert!(dir.path().join("silero_vad.onnx").is_file());
    }

    /// A process that runs until killed (at most a minute).
    fn running_process() -> std::process::Child {
        let mut command = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            c
        };
        command.stdout(std::process::Stdio::null()).spawn().unwrap()
    }

    #[test]
    fn thread_count_follows_physical_cores() {
        // Hyperthreaded: 4 logical processors on 2 cores.
        assert_eq!(thread_count(4, Some(2)), 2);
        // No SMT, or cores unknown: the logical processors.
        assert_eq!(thread_count(4, Some(4)), 4);
        assert_eq!(thread_count(3, None), 3);
        // Never more than this process may use, nor than MAX_THREADS, nor less than one.
        assert_eq!(thread_count(2, Some(8)), 2);
        assert_eq!(thread_count(16, Some(8)), 4);
        assert_eq!(thread_count(1, Some(0)), 1);
    }

    #[test]
    fn cores_are_counted_once_per_sibling_list() {
        let lists = ["0,2\n", "1,3\n", "0,2\n", "1,3\n"].map(String::from);
        assert_eq!(count_cores(lists), Some(2));
        assert_eq!(count_cores(["0-1\n", "0-1"].map(String::from)), Some(1));
        assert_eq!(count_cores(Vec::new()), None);
        if let Some(cores) = physical_cores() {
            assert!(cores >= 1);
        }
    }

    /// Calls `recognizer()` on a thread; the receiver gets its result.
    fn wait_for_recognizer(models: &SpeechModels) -> std::sync::mpsc::Receiver<Result<(), (String, bool)>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = models.clone();
        std::thread::spawn(move || {
            let _ = tx.send(m.recognizer().map(|_| ()));
        });
        rx
    }

    #[test]
    fn stop_releases_callers_waiting_for_a_model_download() {
        let models = SpeechModels::default();
        {
            // A download in progress (no loading thread: nothing ever finishes it here).
            let mut st = models.state();
            st.loading = true;
            st.downloading = true;
        }
        let waiting = wait_for_recognizer(&models);
        assert!(waiting.recv_timeout(Duration::from_millis(200)).is_err(), "waits for the model during the session");
        models.interrupt_waits();
        let result = waiting.recv_timeout(Duration::from_secs(2)).expect("released by stop");
        assert_eq!(result, Err((STILL_DOWNLOADING.to_string(), false)));
        // Utterances still queued after the stop do not wait either.
        assert_eq!(models.recognizer().map(|_| ()), Err((STILL_DOWNLOADING.to_string(), false)));

        // The next session waits for the model again.
        models.preload();
        let next = wait_for_recognizer(&models);
        assert!(next.recv_timeout(Duration::from_millis(200)).is_err());
        {
            let mut st = models.state();
            st.loading = false;
            st.failed = Some("network unreachable".into());
        }
        // The failure of the load is reported once, by the first caller that sees it.
        assert_eq!(next.recv_timeout(Duration::from_secs(2)).unwrap(), Err(("network unreachable".to_string(), true)));
    }

    #[test]
    fn a_wake_word_test_retries_a_model_that_failed_to_load() {
        static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn offline() -> Result<Recognizer> {
            LOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(anyhow!("network unreachable"))
        }
        let models = SpeechModels::with_loader(offline);
        assert_eq!(models.recognizer().map(|_| ()), Err(("network unreachable".to_string(), true)));
        // Callers during a session get the cached failure without a new download each time.
        assert_eq!(models.recognizer().map(|_| ()), Err(("network unreachable".to_string(), false)));
        assert_eq!(LOADS.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A new wake-word test tries again (the network may be back), and reports the failure anew.
        assert_eq!(models.recognizer_for_wake_test().map(|_| ()), Err(("network unreachable".to_string(), true)));
        assert_eq!(LOADS.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn stop_still_waits_for_a_model_loading_from_disk() {
        let models = SpeechModels::default();
        models.state().loading = true;
        let waiting = wait_for_recognizer(&models);
        models.interrupt_waits();
        assert!(waiting.recv_timeout(Duration::from_millis(200)).is_err(), "a few seconds of loading are worth waiting for");
        {
            let mut st = models.state();
            st.loading = false;
            st.failed = Some("bad model file".into());
        }
        assert_eq!(waiting.recv_timeout(Duration::from_secs(2)).unwrap(), Err(("bad model file".to_string(), true)));
    }

    /// Issue #882: the thread that records the meeting waited for the transcription model's
    /// download to end before it read any audio.
    #[test]
    fn a_missing_vad_model_never_waits_for_a_download() {
        let dir = tempfile::tempdir().unwrap();
        let _downloading = DOWNLOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = std::sync::mpsc::channel();
        let models = dir.path().to_path_buf();
        std::thread::spawn(move || {
            let mut vad = ChannelVad::make_in(models);
            let switched = vad.take_up_silero();
            let _ = tx.send((vad.name(), switched));
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(("energy", false)));
    }

    #[test]
    fn the_vad_model_is_fetched_before_a_long_download_and_after_a_load_from_disk() {
        static CALLS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
        fn loader() -> Result<Recognizer> {
            CALLS.lock().unwrap().push("asr");
            Err(anyhow!("no model in this test"))
        }
        let models = SpeechModels { fetch_vad: || CALLS.lock().unwrap().push("vad"), ..SpeechModels::with_loader(loader) };
        for (downloading, order) in [(true, ["vad", "asr"]), (false, ["asr", "vad"])] {
            models.state().downloading = downloading;
            models.load();
            assert_eq!(std::mem::take(&mut *CALLS.lock().unwrap()), order, "downloading: {downloading}");
        }
    }
}
