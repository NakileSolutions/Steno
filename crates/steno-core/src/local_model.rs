//! Local language model for the summaries (issue #507): the catalogue of models offered, their
//! files on disk, the download (on demand, size shown first, SHA-256 checked, cancellable,
//! removable), the helper program that runs them (`steno-llm`) and which ones this machine can run.
//!
//! The models only write summaries: questions, correlation, action checks, project status and
//! every other agent feature need tools and stay with the user's agent (see
//! [`crate::core::AgentCapabilities`]). Nothing is downloaded at install time; nothing leaves the
//! computer at run time. The only network access is the download of a model file the user asked
//! for, from Hugging Face, with `curl` (the system's proxy and certificate settings apply, as for
//! the update check).
//!
//! The catalogue is data (`agent/local-models.json`, versioned): a model is added there, with
//! its URL, SHA-256, size and metadata, without code changes. An `agent/local-models.json` in the
//! data folder replaces it, like the other files of `agent/`.

use crate::core::Inner;
use crate::events::CoreEvent;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Agent id of the local model (`agent.provider`, `agent.tiers.summary.agent`).
pub const AGENT_ID: &str = "local";

/// Catalogue format understood by this version.
const CATALOG_VERSION: u32 = 1;

const BUILTIN_CATALOG: &str = include_str!("../../../agent/local-models.json");

/// Quality measured by the evaluation of `docs/local-model.md` on the synthetic daily meeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// Overall score, 0 to 100.
    pub score: f32,
    /// The model passed the documented threshold.
    pub passed: bool,
    /// Minutes for the 45-minute fixture on the reference machine.
    pub minutes: Option<f32>,
    /// Where it was measured (machine, date).
    pub measured_on: String,
}

/// A model Sténo can download and run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    /// `fast`, `balanced` or `best`.
    pub size_class: String,
    /// File name on disk.
    pub file: String,
    pub url: String,
    pub sha256: String,
    /// Size in bytes.
    pub size: u64,
    pub license: String,
    pub author: String,
    /// Languages it writes well (ISO 639-1).
    pub languages: Vec<String>,
    /// Billions of parameters.
    pub params_b: f32,
    /// Memory needed to run it with a long meeting in context (GiB).
    pub min_ram_gb: u32,
    /// Context window used for a summary (tokens).
    pub n_ctx: u32,
    /// `None`: not measured yet.
    pub quality: Option<Quality>,
}

#[derive(Debug, Clone, Deserialize)]
struct CatalogFile {
    version: u32,
    default: String,
    models: Vec<CatalogModel>,
}

/// An entry is usable: a file name without a path, an https URL, a SHA-256, a size.
fn valid_entry(m: &CatalogModel) -> bool {
    !m.id.is_empty()
        && m.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
        && m.file.ends_with(".gguf")
        && !m.file.contains(['/', '\\'])
        && !m.file.starts_with('.')
        && m.url.starts_with("https://")
        && m.sha256.len() == 64
        && m.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        && m.size > 0
        && m.n_ctx >= 4096
}

fn parse_catalog(text: &str) -> Option<(String, Vec<CatalogModel>)> {
    let f: CatalogFile = serde_json::from_str(text).ok()?;
    if f.version != CATALOG_VERSION {
        return None;
    }
    let models: Vec<CatalogModel> = f
        .models
        .into_iter()
        .filter(valid_entry)
        .map(|mut m| {
            m.sha256 = m.sha256.to_ascii_lowercase();
            m
        })
        .collect();
    if models.is_empty() {
        return None;
    }
    let default = if models.iter().any(|m| m.id == f.default) { f.default } else { models[0].id.clone() };
    Some((default, models))
}

/// Default model id and the models offered: the data folder's catalogue when it reads, else the
/// built-in one.
pub fn catalog() -> (String, Vec<CatalogModel>) {
    let custom = std::fs::read_to_string(crate::paths::home().join("agent").join("local-models.json")).ok();
    if let Some(c) = custom.as_deref().and_then(parse_catalog) {
        return c;
    }
    parse_catalog(BUILTIN_CATALOG).unwrap_or_default()
}

/// The model `id`, or the default one when the catalogue no longer offers it.
pub(crate) fn model(id: &str) -> Option<CatalogModel> {
    let (default, models) = catalog();
    models.iter().find(|m| m.id == id).or_else(|| models.iter().find(|m| m.id == default)).cloned()
}

/// Folder of the downloaded models: `<data>/models/llm`.
pub(crate) fn models_dir() -> PathBuf {
    crate::paths::home().join("models").join("llm")
}

pub(crate) fn model_path(m: &CatalogModel) -> PathBuf {
    models_dir().join(&m.file)
}

fn partial_path(m: &CatalogModel) -> PathBuf {
    models_dir().join(format!("{}.part", m.file))
}

/// The model's file is there with its full size (its checksum was checked when it was downloaded).
pub(crate) fn installed(m: &CatalogModel) -> bool {
    std::fs::metadata(model_path(m)).is_ok_and(|md| md.is_file() && md.len() == m.size)
}

/// The helper program: `STENO_LLM` (development, tests), the Cargo binary next to the running
/// program (a development build), `steno-llm` next to it (app bundle, Linux install folder,
/// `.deb`), the app's install folders (the CLI in `~/.local/bin`), then the `PATH`.
pub(crate) fn helper() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("STENO_LLM").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let mut candidates = vec![];
    if let Some(d) = &exe_dir {
        // The Cargo binary first: in a development build, `tauri-build` leaves the placeholder
        // of `bundle.externalBin` as `steno-llm` next to it.
        candidates.push(d.join("steno-llm-runner"));
        candidates.push(d.join("steno-llm"));
    }
    if let Some(h) = dirs::home_dir() {
        candidates.push(h.join(".local/lib/steno/steno-llm"));
    }
    candidates.push(PathBuf::from("/Applications/Steno.app/Contents/MacOS/steno-llm"));
    candidates.into_iter().find(|p| p.is_file()).or_else(|| crate::paths::resolve_program("steno-llm").ok())
}

/// This machine.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Machine {
    pub ram_gb: Option<u32>,
    pub cores: u32,
    /// Apple Silicon: the model runs on the GPU (Metal).
    pub apple_silicon: bool,
    /// x86-64 CPU with AVX2 and FMA, which the helper needs (`false` on an older CPU).
    pub cpu_supported: bool,
}

/// Total memory in GiB, from `MemTotal` of `/proc/meminfo`.
pub(crate) fn parse_meminfo(text: &str) -> Option<u32> {
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    u32::try_from(kb.div_ceil(1024 * 1024)).ok()
}

#[cfg(target_os = "linux")]
fn total_ram_gb() -> Option<u32> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(target_os = "macos")]
fn total_ram_gb() -> Option<u32> {
    let out = crate::paths::command("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    let bytes: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    u32::try_from(bytes.div_ceil(1024 * 1024 * 1024)).ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn total_ram_gb() -> Option<u32> {
    None
}

/// The CPU has the instructions the helper was built for (AVX2 and FMA on x86-64).
#[cfg(target_arch = "x86_64")]
fn cpu_supported() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_supported() -> bool {
    true
}

pub(crate) fn machine() -> Machine {
    Machine {
        ram_gb: total_ram_gb(),
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as u32,
        apple_silicon: cfg!(all(target_os = "macos", target_arch = "aarch64")),
        cpu_supported: cpu_supported(),
    }
}

/// Time to write the summary of a 45-minute meeting (about 14 000 tokens read, 3 000 written,
/// self-check included), from throughputs measured on the reference machines of
/// `docs/local-model.md`, scaled by the model size and the number of cores.
pub(crate) fn estimate_minutes(m: &CatalogModel, apple_silicon: bool, cores: u32) -> u32 {
    let (read_tok, written_tok) = (14_000.0_f32, 3_000.0_f32);
    let scale = (m.params_b / 8.0).max(0.1);
    let (read_rate, write_rate) = if apple_silicon {
        // M1-class GPU, 8B Q4: ≈ 250 tokens/s read, ≈ 15 tokens/s written.
        (250.0 / scale, 15.0 / scale)
    } else {
        // CPU with AVX2, 8B Q4, per 4 cores: ≈ 20 tokens/s read, ≈ 3 tokens/s written.
        let c = (cores.clamp(2, 16) as f32) / 4.0;
        (20.0 * c / scale, 3.0 * c.sqrt() / scale)
    };
    let seconds = read_tok / read_rate + written_tok / write_rate;
    (seconds / 60.0).ceil() as u32
}

/// Whether this machine can run `m`: `ok`, `slow` (on the CPU, minutes per meeting) or
/// `insufficient` (not enough memory, or a CPU without AVX2).
pub(crate) fn verdict(m: &CatalogModel, hw: &Machine) -> &'static str {
    if !hw.cpu_supported || hw.ram_gb.is_some_and(|r| r < m.min_ram_gb) {
        "insufficient"
    } else if hw.apple_silicon {
        "ok"
    } else {
        "slow"
    }
}

/// A catalogue entry with its state on this machine.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalModelEntry {
    #[serde(flatten)]
    pub model: CatalogModel,
    pub installed: bool,
    /// `ok`, `slow` (on the CPU) or `insufficient` on this machine.
    pub verdict: String,
    /// Estimated minutes for a 45-minute meeting (`None` when it cannot run).
    pub minutes_per_meeting: Option<u32>,
}

/// Download in progress (one at a time).
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Download {
    pub model: String,
    pub received: u64,
    pub total: u64,
    /// `downloading`, `verifying`, `done`, `failed` or `cancelled`.
    pub state: String,
    pub error: Option<String>,
}

/// The catalogue, the model chosen in the settings and this machine, for Settings and `steno doctor`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalModelStatus {
    /// Model chosen in the settings (`agent.local_model`, or the default one).
    pub active: String,
    pub models: Vec<LocalModelEntry>,
    /// The helper program was found (it ships with the app).
    pub helper: bool,
    pub machine: Machine,
    pub download: Option<Download>,
}

pub(crate) fn status(inner: &Inner) -> LocalModelStatus {
    let hw = machine();
    let (_, models) = catalog();
    let active = model(&inner.settings().agent.local_model).map(|m| m.id).unwrap_or_default();
    LocalModelStatus {
        active,
        models: models
            .into_iter()
            .map(|m| {
                let v = verdict(&m, &hw);
                LocalModelEntry {
                    installed: installed(&m),
                    verdict: v.into(),
                    minutes_per_meeting: (v != "insufficient").then(|| estimate_minutes(&m, hw.apple_silicon, hw.cores)),
                    model: m,
                }
            })
            .collect(),
        helper: helper().is_some(),
        machine: hw,
        download: inner.local_download.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(d, _)| d.clone()),
    }
}

/// SHA-256 of a file, hex.
fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn set_download(inner: &Inner, d: Download, cancel: &CancellationToken) {
    *inner.local_download.lock().unwrap_or_else(|e| e.into_inner()) = Some((d.clone(), cancel.clone()));
    inner.emit(CoreEvent::LocalModel(d));
}

fn catalog_model(id: &str) -> Result<CatalogModel> {
    catalog()
        .1
        .into_iter()
        .find(|m| m.id == id)
        .with_context(|| format!("modèle local inconnu : {}", crate::prompts::sanitize_inline(id, 60)))
}

/// Starts downloading the model `id` (nothing if it is already there; refused while another one
/// is being downloaded). Progress comes as `steno://local-model` events.
pub(crate) fn start_download(inner: std::sync::Arc<Inner>, id: &str) -> Result<LocalModelStatus> {
    let m = catalog_model(id)?;
    if installed(&m) {
        return Ok(status(&inner));
    }
    {
        let current = inner.local_download.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((d, _)) = current.as_ref().filter(|(d, _)| d.state == "downloading" || d.state == "verifying") {
            if d.model == m.id {
                drop(current);
                return Ok(status(&inner));
            }
            bail!("un autre modèle local est en cours de téléchargement");
        }
    }
    let curl = crate::paths::resolve_program("curl").context("curl introuvable")?;
    crate::paths::create_private_dir(&models_dir())?;
    let cancel = CancellationToken::new();
    let received = std::fs::metadata(partial_path(&m)).map(|md| md.len()).unwrap_or(0);
    set_download(&inner, Download { model: m.id.clone(), received, total: m.size, state: "downloading".into(), error: None }, &cancel);
    let task_inner = inner.clone();
    inner.tasks.spawn(async move {
        let result = download(&task_inner, &m, &curl, &cancel).await;
        let mut d = Download { model: m.id.clone(), received: 0, total: m.size, state: String::new(), error: None };
        match result {
            Ok(()) => {
                d.received = m.size;
                d.state = "done".into();
            }
            Err(_) if cancel.is_cancelled() => d.state = "cancelled".into(),
            Err(e) => {
                tracing::warn!("local model download failed: {e:#}");
                d.state = "failed".into();
                d.error = Some(crate::i18n_messages::localize(task_inner.lang(), &format!("{e:#}")));
            }
        }
        set_download(&task_inner, d, &cancel);
    });
    Ok(status(&inner))
}

async fn download(inner: &Inner, m: &CatalogModel, curl: &Path, cancel: &CancellationToken) -> Result<()> {
    let part = partial_path(m);
    let progress = |received: u64, state: &str| Download { model: m.id.clone(), received, total: m.size, state: state.into(), error: None };
    // `-C -` resumes a partial file left by an interrupted download.
    let mut child = crate::paths::async_command(curl)
        .args(["-fsSL", "--retry", "3", "-C", "-", "-o"])
        .arg(&part)
        .arg(&m.url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("téléchargement du modèle local impossible")?;
    let status = loop {
        tokio::select! {
            s = child.wait() => break s?,
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = std::fs::remove_file(&part);
                bail!("téléchargement annulé");
            }
            _ = tokio::time::sleep(Duration::from_millis(700)) => {
                let received = std::fs::metadata(&part).map(|md| md.len()).unwrap_or(0);
                set_download(inner, progress(received, "downloading"), cancel);
            }
        }
    };
    if !status.success() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            use tokio::io::AsyncReadExt;
            let _ = e.read_to_string(&mut err).await;
        }
        bail!("téléchargement du modèle local impossible : {}", crate::prompts::sanitize_inline(err.trim(), 300));
    }
    set_download(inner, progress(m.size, "verifying"), cancel);
    let path = part.clone();
    let sum = tokio::task::spawn_blocking(move || sha256_file(&path)).await??;
    if sum != m.sha256 {
        let _ = std::fs::remove_file(&part);
        bail!("fichier du modèle local corrompu (somme de contrôle différente) : téléchargez-le à nouveau");
    }
    std::fs::rename(&part, model_path(m))?;
    tracing::info!("local model {} downloaded and checked", m.id);
    Ok(())
}

/// Removes a model's file, and stops its download.
pub(crate) fn delete(inner: &Inner, id: &str) -> Result<LocalModelStatus> {
    let m = catalog_model(id)?;
    {
        let mut current = inner.local_download.lock().unwrap_or_else(|e| e.into_inner());
        if current.as_ref().is_some_and(|(d, _)| d.model == m.id)
            && let Some((_, cancel)) = current.take()
        {
            cancel.cancel();
        }
    }
    for p in [model_path(&m), partial_path(&m)] {
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("suppression de {}", p.display())),
        }
    }
    Ok(status(inner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_catalogue_is_well_formed() {
        let (default, models) = parse_catalog(BUILTIN_CATALOG).expect("built-in catalogue");
        let raw: serde_json::Value = serde_json::from_str(BUILTIN_CATALOG).unwrap();
        assert_eq!(models.len(), raw["models"].as_array().unwrap().len(), "every built-in entry is valid");
        assert!(models.len() >= 2 && models.iter().any(|m| m.id == default));
        for m in &models {
            assert!(m.url.starts_with("https://huggingface.co/") && m.url.ends_with(&m.file), "{}", m.id);
            assert!(["Apache-2.0", "MIT"].contains(&m.license.as_str()), "{}: redistributable license", m.id);
            assert!(m.languages.iter().any(|l| l == "fr") && m.languages.iter().any(|l| l == "en"), "{}", m.id);
            assert!(["fast", "balanced", "best"].contains(&m.size_class.as_str()), "{}", m.id);
        }
    }

    #[test]
    fn invalid_entries_are_left_out() {
        let entry = |id: &str, file: &str, url: &str| {
            serde_json::json!({ "id": id, "name": "n", "size_class": "fast", "file": file, "url": url,
                "sha256": "a".repeat(64), "size": 1, "license": "MIT", "author": "a", "languages": ["fr"],
                "params_b": 1.0, "min_ram_gb": 1, "n_ctx": 8192, "quality": null })
        };
        let text = serde_json::json!({ "version": 1, "default": "absent", "models": [
            entry("ok", "m.gguf", "https://example.test/m.gguf"),
            entry("path", "../m.gguf", "https://example.test/m.gguf"),
            entry("http", "m.gguf", "http://example.test/m.gguf"),
            entry("bad id", "m.gguf", "https://example.test/m.gguf"),
        ]})
        .to_string();
        let (default, models) = parse_catalog(&text).unwrap();
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["ok"]);
        assert_eq!(default, "ok", "an unknown default falls back to the first model");
        assert!(parse_catalog(&text.replace("\"version\":1", "\"version\":2")).is_none(), "a newer format is not read");
        assert!(parse_catalog("{").is_none());
    }

    #[test]
    fn estimates_and_verdicts_follow_the_hardware() {
        let (_, models) = parse_catalog(BUILTIN_CATALOG).unwrap();
        let m = models.iter().find(|m| m.size_class == "balanced").unwrap();
        let mac = estimate_minutes(m, true, 8);
        let cpu4 = estimate_minutes(m, false, 4);
        let cpu16 = estimate_minutes(m, false, 16);
        assert!(mac < cpu16 && cpu16 < cpu4, "{mac} {cpu16} {cpu4}");
        let small = models.iter().find(|m| m.size_class == "fast").unwrap();
        assert!(estimate_minutes(small, false, 4) < cpu4);
        let hw = |ram, apple, cpu| Machine { ram_gb: Some(ram), cores: 8, apple_silicon: apple, cpu_supported: cpu };
        assert_eq!(verdict(m, &hw(16, true, true)), "ok");
        assert_eq!(verdict(m, &hw(16, false, true)), "slow");
        assert_eq!(verdict(m, &hw(8, true, true)), "insufficient", "not enough memory");
        assert_eq!(verdict(m, &hw(64, false, false)), "insufficient", "no AVX2");
    }

    #[test]
    fn memory_from_meminfo() {
        assert_eq!(parse_meminfo("MemTotal:       16303428 kB\nMemFree: 1 kB\n"), Some(16));
        assert_eq!(parse_meminfo("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn checksum_of_a_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
