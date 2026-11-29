//! External converters (`textutil`, `antiword`, `catdoc`), PDF and the document dispatcher.

use super::archive::{docx_text, odt_text};
use super::html::html_text;
use super::rtf::rtf_text;
use super::{CONVERT_TIMEOUT, MAX_CONVERT_OUTPUT, extension};
use anyhow::{Context, Result, bail};

/// External converter: output read up to 16 MB, maximum duration (process killed beyond).
fn run_converter(cmd: &mut std::process::Command, tool: &str, name: &str, spawn_error: String) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context(spawn_error)?;
    let mut stdout = child.stdout.take().context("stdout")?;
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = (&mut stdout).take(MAX_CONVERT_OUTPUT).read_to_end(&mut b);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        b
    });
    let deadline = std::time::Instant::now() + CONVERT_TIMEOUT;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("conversion de « {name} » trop longue (plus de {} s)", CONVERT_TIMEOUT.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        bail!("document illisible (conversion par {tool} impossible)");
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Private temporary folder (700), removed in every case.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Result<TempDir> {
        let dir = std::env::temp_dir().join(format!("steno-ctx-{}", uuid::Uuid::new_v4().simple()));
        crate::paths::create_private_dir(&dir)?;
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Conversion through `textutil` (macOS): Word, RTF, ODT, HTML. No external resources are
/// loaded (`-noload`, `-nostore`); output and duration are bounded.
#[cfg(target_os = "macos")]
fn textutil_text(name: &str, bytes: &[u8]) -> Result<String> {
    let dir = TempDir::new()?;
    let src = dir.0.join(format!("source.{}", extension(name)));
    crate::paths::write_private(&src, bytes)?;
    let mut cmd = crate::paths::command("/usr/bin/textutil");
    cmd.args(["-noload", "-nostore", "-convert", "txt", "-stdout"]).arg(&src);
    let out = run_converter(&mut cmd, "textutil", name, "textutil introuvable".into())?;
    // textutil renders line breaks (RTF `\line`, ODT `<text:line-break/>`) as U+2028 and
    // paragraph separators as U+2029: same plain newlines as the portable reader.
    Ok(out.replace(['\u{2028}', '\u{2029}'], "\n"))
}

/// Text of a PDF; a malformed file that would make the library panic becomes an error.
pub(super) fn pdf_text(bytes: &[u8]) -> Result<String> {
    match std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)) {
        Ok(r) => r.map_err(|e| anyhow::anyhow!("PDF illisible : {e}")),
        Err(_) => bail!("PDF illisible : fichier malformé"),
    }
}

/// Texte d'un document Word, RTF, ODT ou HTML. Sur macOS, `textutil` d'abord, puis la lecture
/// en Rust si `textutil` échoue.
pub(super) fn document_text(name: &str, bytes: &[u8]) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        // textutil reads any file as plain text: a docx or odt that is not a zip archive
        // would come back as its raw bytes instead of an error.
        if matches!(extension(name).as_str(), "docx" | "odt") && !bytes.starts_with(b"PK") {
            return portable_document_text(name, bytes);
        }
        textutil_text(name, bytes).or_else(|e| portable_document_text(name, bytes).map_err(|_| e))
    }
    #[cfg(not(target_os = "macos"))]
    {
        portable_document_text(name, bytes)
    }
}

/// Lecture sans outil du système (sauf `.doc` : `antiword` ou `catdoc`).
fn portable_document_text(name: &str, bytes: &[u8]) -> Result<String> {
    match extension(name).as_str() {
        "docx" => docx_text(bytes),
        "odt" => odt_text(bytes),
        "html" | "htm" => Ok(html_text(&String::from_utf8_lossy(bytes))),
        "rtf" => Ok(rtf_text(&String::from_utf8_lossy(bytes))),
        _ => legacy_doc_text(name, bytes),
    }
}

/// Ancien format Word (`.doc`) : `antiword` ou `catdoc`, s'ils sont installés.
fn legacy_doc_text(name: &str, bytes: &[u8]) -> Result<String> {
    let tools: [(&str, &[&str]); 2] = [("antiword", &["-w", "0"]), ("catdoc", &["-w"])];
    let Some((tool, args)) = tools.iter().find_map(|(t, a)| crate::paths::resolve_program(t).ok().map(|p| (p, *a))) else {
        bail!("document Word .doc illisible : installez antiword ou catdoc, ou enregistrez-le en .docx");
    };
    let dir = TempDir::new()?;
    let src = dir.0.join("source.doc");
    crate::paths::write_private(&src, bytes)?;
    let label = tool.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let spawn_error = format!("impossible de lancer {}", tool.display());
    run_converter(crate::paths::command(&tool).args(args).arg(&src), &label, name, spawn_error)
}
