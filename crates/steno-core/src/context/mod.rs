//! Contexte d'une réunion : texte libre, modèle de compte rendu et documents joints.
//!
//! Les documents sont convertis en texte à l'ajout (PDF, Excel/ODS/CSV, Word/RTF/ODT/HTML, texte
//! brut) : l'agent du compte rendu les lit dans la demande, sans outil. Word (docx), OpenDocument
//! (odt), HTML et RTF sont lus en Rust (sur macOS, `textutil` d'abord) ; l'ancien format Word
//! (`.doc`) passe par `textutil` sur macOS, `antiword` ou `catdoc` ailleurs.
//! Le texte de chaque document est plafonné pour garder une demande raisonnable.

mod archive;
mod convert;
mod encoding;
mod html;
mod ods;
mod pdf;
mod rtf;
mod spreadsheet;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail};
use archive::check_archive;
use convert::document_text;
use pdf::pdf_text;
use serde::{Deserialize, Serialize};
use spreadsheet::spreadsheet_text;

/// Taille maximale d'un fichier joint.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Texte gardé par document (caractères).
pub(crate) const MAX_FILE_CHARS: usize = 60_000;
/// Free text kept as a base context (characters).
pub(crate) const MAX_CONTEXT_CHARS: usize = MAX_FILE_CHARS;
/// Texte de tous les documents d'une réunion envoyé à l'agent (caractères).
pub(crate) const MAX_TOTAL_CHARS: usize = 150_000;
/// Text of a project's documents sent with each of its meetings (characters), within
/// `MAX_TOTAL_CHARS`: the meeting's own documents come first.
pub const MAX_PROJECT_CHARS: usize = 100_000;
/// Archive (xlsx, ods, docx, odt): total decompressed size and number of internal files.
pub(crate) const MAX_UNZIPPED_BYTES: u64 = 200 * 1024 * 1024;
pub(crate) const MAX_ZIP_ENTRIES: usize = 2_000;
/// Raw text kept from a document before it is tidied and capped (bytes): a small file can expand
/// into far more text (repeated cells, spaces, glyphs), which is cut there and flagged truncated.
pub(crate) const MAX_RAW_TEXT: usize = 16 * 1024 * 1024;
/// External converters (`textutil`, `antiword`, `catdoc`): duration and text read at most.
const CONVERT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const MAX_CONVERT_OUTPUT: u64 = MAX_RAW_TEXT as u64;

/// Formats acceptés (extension → nature).
pub(crate) const ACCEPTED: &[(&str, &str)] = &[
    ("pdf", "pdf"),
    ("xlsx", "tableur"),
    ("xlsm", "tableur"),
    ("xls", "tableur"),
    ("ods", "tableur"),
    ("csv", "csv"),
    ("tsv", "csv"),
    ("docx", "document"),
    ("doc", "document"),
    ("rtf", "document"),
    ("odt", "document"),
    ("html", "document"),
    ("htm", "document"),
    ("md", "texte"),
    ("markdown", "texte"),
    ("txt", "texte"),
    ("json", "texte"),
    ("yaml", "texte"),
    ("yml", "texte"),
    ("xml", "texte"),
    ("log", "texte"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextFile {
    pub id: i64,
    pub meeting_id: String,
    pub name: String,
    /// `pdf | tableur | csv | document | texte`.
    pub kind: String,
    /// Taille du fichier d'origine (octets).
    pub size: i64,
    /// Longueur du texte extrait (caractères).
    pub chars: i64,
    pub truncated: bool,
    pub added_at: String,
}

/// Contexte complet d'une réunion (sans le texte des documents).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct MeetingContext {
    pub meeting_id: String,
    /// Until when the meeting may be resumed (`resume_meeting`); `None` when it may not.
    #[serde(default)]
    pub resumable_until: Option<String>,
    pub text: String,
    /// Modèle de compte rendu choisi (`None` = modèle par défaut des réglages).
    pub template: Option<String>,
    pub files: Vec<ContextFile>,
    /// Heure (UTC) à laquelle la rédaction du compte rendu démarrera, si elle attend encore :
    /// délai laissé après la réunion pour ajouter du contexte.
    #[serde(default)]
    pub report_at: Option<String>,
    /// Format repris de la dernière réunion du même titre quand aucun n'est choisi ici
    /// (prime sur le format par défaut des réglages).
    #[serde(default)]
    pub inherited_template: Option<String>,
    /// Where `inherited_template` comes from: `project` (the meeting's project) or `title`
    /// (the last meeting with the same title).
    #[serde(default)]
    pub inherited_source: Option<String>,
    /// Calendar series of the recurring event the meeting comes from, its title, and the project
    /// that series is linked to.
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub series_title: Option<String>,
    #[serde(default)]
    pub series_project_id: Option<i64>,
    /// The summary or the correlation waits for the agent's quota to come back: which, the agent,
    /// and the next try.
    #[serde(default)]
    pub quota: Option<crate::quota::QuotaWait>,
    /// Summary and correlation being written, or queued to start now (`report`, `correlate`).
    /// One waiting for the delay to add context or for the agent's quota is not listed: `report_at`
    /// and `quota` tell that wait.
    #[serde(default)]
    pub in_progress: Vec<crate::model::JobKind>,
    /// The meeting's last summary or correlation, when it failed: which, and why.
    #[serde(default)]
    pub failure: Option<JobFailure>,
}

/// The meeting's last summary or correlation failed (`MeetingContext.failure`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobFailure {
    /// `report` or `correlate`.
    pub kind: crate::model::JobKind,
    /// Why, in the user's language.
    pub error: String,
}

fn extension(name: &str) -> String {
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Nature d'un fichier d'après son extension, ou erreur si le format n'est pas pris en charge.
pub(crate) fn kind_of(name: &str) -> Result<&'static str> {
    let ext = extension(name);
    ACCEPTED
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, k)| *k)
        .with_context(|| format!("format non pris en charge : « {name} » (PDF, Excel, CSV, Word, Markdown ou texte)"))
}

/// Coupe un texte à `max` caractères (sur une fin de ligne si possible).
pub(crate) fn cap(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind('\n') {
        Some(i) if i > cut.len() / 2 => cut[..i].to_string(),
        _ => cut,
    };
    (cut, true)
}

/// Nettoyage commun : fins de ligne, espaces en fin de ligne, lignes vides en série.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let l = line.trim_end();
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Texte d'un document : `(nature, texte, tronqué)`.
pub(crate) fn extract(name: &str, bytes: &[u8]) -> Result<(&'static str, String, bool)> {
    if bytes.len() > MAX_FILE_BYTES {
        bail!("« {name} » dépasse {} Mo", MAX_FILE_BYTES / 1024 / 1024);
    }
    let kind = kind_of(name)?;
    if matches!(kind, "tableur" | "document") {
        check_archive(bytes, MAX_UNZIPPED_BYTES)?;
    }
    let (raw, cut_early) = match kind {
        "pdf" => pdf_text(bytes)?,
        "tableur" => spreadsheet_text(bytes)?,
        "document" => document_text(name, bytes)?,
        _ => (encoding::decode_text(bytes), false),
    };
    let text = tidy(&raw);
    if text.is_empty() {
        bail!("aucun texte trouvé dans « {name} » (document scanné ?)");
    }
    let (text, truncated) = cap(&text, MAX_FILE_CHARS);
    Ok((kind, text, truncated || cut_early))
}
