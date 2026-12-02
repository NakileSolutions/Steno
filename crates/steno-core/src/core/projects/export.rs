//! The whole project as one Markdown document.

use super::Core;
use crate::db::ExportedReport;
use crate::i18n;
use crate::model::{Action, ActionFilter, CheckStatus, Decision, Project, ProjectStatus};
use anyhow::Result;

impl Core {
    /// The whole project as one Markdown document, for the user to keep or share by hand: base
    /// context, status, actions (open with their checks, then done), decisions (standing, then
    /// replaced) and every summary, oldest first. A local export: nothing is sent anywhere. Made to
    /// be shared: confidential meetings are left out (their summaries, actions and decisions), as
    /// from the automatic export.
    pub fn export_project_markdown(&self, id: i64) -> Result<String> {
        let hidden = self.inner.db.confidential_meeting_ids()?;
        let mut actions = self.inner.db.list_actions(&ActionFilter { project_id: Some(id), ..Default::default() })?;
        actions.retain(|a| !hidden.contains(&a.meeting_id));
        // As if confidential meetings did not exist: none of their decisions, and one they replaced
        // still stands.
        let mut decisions = self.inner.db.list_decisions(None, Some(id))?;
        decisions.retain(|d| !hidden.contains(&d.meeting_id));
        for d in &mut decisions {
            if d.replaced_in.as_ref().is_some_and(|m| hidden.contains(m)) {
                d.replaced_in = None;
                d.replaced_by = None;
            }
        }
        let export = ProjectExport {
            lang: self.inner.lang(),
            project: self.project(id)?,
            status: self.inner.db.project_status(id)?,
            actions,
            decisions,
            reports: self.inner.db.project_reports_for_export(id)?,
        };
        Ok(export.markdown(&jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string()))
    }
}

/// What the document is written from.
struct ProjectExport {
    lang: &'static str,
    project: Project,
    status: Option<ProjectStatus>,
    actions: Vec<Action>,
    decisions: Vec<Decision>,
    reports: Vec<ExportedReport>,
}

impl ProjectExport {
    fn tr(&self, fr: &str, en: &str) -> String {
        i18n::tr(self.lang, fr, en)
    }

    fn markdown(&self, today: &str) -> String {
        let mut out = format!("# {}\n\n_{} {today}_\n", self.project.name, self.tr("Exporté de Sténo le", "Exported from Sténo on"));
        let context = self.project.context.trim();
        if !context.is_empty() {
            out.push_str(&format!("\n## {}\n\n{context}\n", self.tr("Contexte de base", "Base context")));
        }
        if let Some(s) = self.status.as_ref().filter(|s| !s.markdown.trim().is_empty()) {
            out.push_str(&format!(
                "\n## {} ({})\n\n{}\n",
                self.tr("État du projet", "Project status"),
                day(&s.updated_at),
                demote(&s.markdown, 1)
            ));
        }
        self.push_actions(&mut out);
        self.push_decisions(&mut out);
        if !self.reports.is_empty() {
            out.push_str(&format!("\n## {}\n", self.tr("Comptes rendus", "Summaries")));
            for r in &self.reports {
                let title = r.title.clone().unwrap_or_else(|| self.tr("Réunion sans titre", "Untitled meeting"));
                out.push_str(&format!("\n### {title} — {}\n\n{}\n", day(&r.started_at), demote(strip_title(&r.markdown), 2)));
            }
        }
        out
    }

    fn push_actions(&self, out: &mut String) {
        for (status, fr, en) in [("open", "Actions en attente", "Pending actions"), ("done", "Actions faites", "Done actions")] {
            let list: Vec<String> = self.actions.iter().filter(|a| a.status == status).map(|a| self.action_line(a)).collect();
            push_list(out, &self.tr(fr, en), &list);
        }
    }

    fn action_line(&self, a: &Action) -> String {
        let mut l = format!("- {}{}", a.owner.as_deref().map(|o| format!("**{o}** — ")).unwrap_or_default(), a.text);
        if let Some(d) = a.due.as_deref().filter(|d| !d.trim().is_empty()) {
            l.push_str(&format!(" — {d}"));
        }
        if let Some(m) = &a.meeting_started_at {
            l.push_str(&format!(" ({})", day(m)));
        }
        if a.status == "open"
            && let Some(c) = &a.check
        {
            let evidence = match c.url.as_deref() {
                Some(url) => format!("[{}]({url})", if c.evidence.is_empty() { url } else { &c.evidence }),
                None => c.evidence.clone(),
            };
            l.push_str(&format!(
                "\n  - {} {} — {evidence}",
                self.tr("Vérification de l'agent :", "Agent check:"),
                self.check_label(c.status)
            ));
        }
        l
    }

    /// Same labels as the app (`ProjectBrief.svelte`).
    fn check_label(&self, status: CheckStatus) -> String {
        match status {
            CheckStatus::Done => self.tr("semble faite", "looks done"),
            CheckStatus::InProgress => self.tr("en cours", "in progress"),
            CheckStatus::NotStarted => self.tr("pas commencée", "not started"),
            CheckStatus::Unknown => self.tr("rien trouvé", "nothing found"),
        }
    }

    fn push_decisions(&self, out: &mut String) {
        let (standing, replaced): (Vec<&Decision>, Vec<&Decision>) = self.decisions.iter().partition(|d| d.replaced_in.is_none());
        let standing: Vec<String> = standing.iter().map(|d| format!("- {} ({})", d.text, day(&d.created_at))).collect();
        push_list(out, &self.tr("Décisions", "Decisions"), &standing);
        let replaced: Vec<String> = replaced
            .iter()
            .map(|d| format!("- ~~{}~~ ({}) → {}", d.text, day(&d.created_at), d.replaced_by.as_deref().unwrap_or("")))
            .collect();
        push_list(out, &self.tr("Décisions remplacées", "Replaced decisions"), &replaced);
    }
}

fn push_list(out: &mut String, heading: &str, lines: &[String]) {
    if !lines.is_empty() {
        out.push_str(&format!("\n## {heading}\n\n{}\n", lines.join("\n")));
    }
}

fn day(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

/// Markdown headings pushed `by` levels down (at most `######`), so a document fits under the
/// export's own headings.
fn demote(md: &str, by: usize) -> String {
    let mut fence = false;
    md.trim()
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("```") {
                fence = !fence;
            }
            let level = l.chars().take_while(|c| *c == '#').count();
            if !fence && level > 0 && l[level..].starts_with(' ') {
                format!("{}{}", "#".repeat((level + by).min(6)), &l[level..])
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A summary without its own first-level title (the export gives one with the date).
fn strip_title(md: &str) -> &str {
    let t = md.trim_start();
    if t.starts_with("# ") { t.split_once('\n').map_or("", |(_, rest)| rest) } else { t }
}
