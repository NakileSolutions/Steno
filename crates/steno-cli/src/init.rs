//! `steno init` : assistant de premier lancement en ligne de commande (PLAN §14).

use anyhow::Result;
use std::io::Write;
use std::path::{Path, PathBuf};
use steno_core::core::Core;
use steno_core::i18n::tr;
use steno_core::model::CorrelationMode;

/// Asks a question; an empty answer is `default`. The end of the input stops the wizard (an error)
/// instead of taking the default of every remaining question, test call included.
async fn ask(q: &str, default: &str, lang: &str) -> std::io::Result<String> {
    out!("{q}{} ", if default.is_empty() { String::new() } else { format!(" [{default}]") })?;
    std::io::stdout().flush()?;
    let s = read_line().await?;
    if s.is_empty() {
        outln!()?;
        let message = tr(lang, "entrée terminée : assistant interrompu", "input ended: wizard stopped");
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, message));
    }
    let s = s.trim().to_string();
    Ok(if s.is_empty() { default.to_string() } else { s })
}

/// One line of the standard input (empty at its end), read on a thread of its own: the wizard keeps
/// waiting asynchronously, so that Ctrl+C stops it at a question too (`steno init` waits for the
/// stop signal next to it, see `until_stopped`). A reader still waiting then ends with the process.
async fn read_line() -> std::io::Result<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = tx.send(std::io::stdin().read_line(&mut line).map(|_| line));
    });
    rx.await.map_err(|e| std::io::Error::other(format!("standard input reader stopped: {e}")))?
}

/// Agent named by `answer`, among `(id, name)` in the order of the list shown: its number in
/// that list, its id or its name, case ignored.
fn agent_choice<'a>(agents: &[(&'a str, &str)], answer: &str) -> Option<&'a str> {
    let answer = answer.trim();
    if let Ok(n) = answer.parse::<usize>() {
        return n.checked_sub(1).and_then(|i| agents.get(i)).map(|(id, _)| *id);
    }
    agents.iter().find(|(id, name)| id.eq_ignore_ascii_case(answer) || name.to_lowercase() == answer.to_lowercase()).map(|(id, _)| *id)
}

/// The warning of `DiskReadWarning.svelte`, for an agent whose file reads Sténo does not limit.
fn disk_read_warning(lang: &str, name: &str) -> String {
    tr(
        lang,
        &format!(
            "   ⚠️  {name} : cet agent peut lire les fichiers de votre ordinateur, y compris les données de Sténo avec vos réunions confidentielles."
        ),
        &format!("   ⚠️  {name}: this agent can read files on your computer, including Sténo's data with your confidential meetings."),
    )
}

/// The warning of an agent that may write files despite Sténo's read-only settings (D-008).
fn disk_write_warning(lang: &str, name: &str) -> String {
    tr(
        lang,
        &format!(
            "   ⚠️  {name} : cet agent peut écrire des fichiers sur votre ordinateur, et les réglages de lecture seule de Sténo ne l'en empêchent pas."
        ),
        &format!("   ⚠️  {name}: this agent can write files on your computer, and Sténo's read-only settings do not prevent it."),
    )
}

/// Correlation mode named by `answer`, case ignored, `-` or a space accepted for `_`.
fn correlation_choice(answer: &str) -> Option<CorrelationMode> {
    CorrelationMode::parse(&answer.trim().to_lowercase().replace(['-', ' '], "_"))
}

/// A leading `~` or `~/` replaced by the home folder (`home`); any other path as typed.
fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// A yes/no question, its hint in the wizard's language; `o` (oui) and `y` (yes) both mean yes.
async fn yes(q: &str, default: bool, lang: &str) -> std::io::Result<bool> {
    let hint = match (lang == "en", default) {
        (true, true) => "Y/n",
        (true, false) => "y/N",
        (false, true) => "O/n",
        (false, false) => "o/N",
    };
    let a = ask(&format!("{q} ({hint})"), "", lang).await?.to_lowercase();
    Ok(if a.is_empty() { default } else { a.starts_with('o') || a.starts_with('y') })
}

pub(crate) async fn run(core: &Core) -> Result<()> {
    let lang = core.settings().lang();
    let tr = |fr: &str, en: &str| tr(lang, fr, en);
    outln!(
        "{}\n",
        tr(
            "Bienvenue dans Sténo. Six étapes, toutes modifiables ensuite dans l'app.",
            "Welcome to Sténo. Six steps, all of which can be changed later in the app."
        )
    )?;

    // 1. Permissions (macOS) ou son (Linux)
    if cfg!(target_os = "macos") {
        outln!("{}", tr("1/6 — Permissions macOS", "1/6 — macOS permissions"))?;
        outln!(
            "{}",
            tr(
                "   Micro, « Enregistrement de l'écran et de l'audio système » et Accessibilité sont",
                "   Microphone, “Screen & System Audio Recording” and Accessibility are asked for"
            )
        )?;
        outln!(
            "{}\n",
            tr(
                "   demandés au premier lancement de Steno.app. Vérification : `steno doctor`.",
                "   when Steno.app first starts. To check: `steno doctor`."
            )
        )?;
    } else {
        outln!("{}", tr("1/6 — Son", "1/6 — Sound"))?;
        match steno_core::permissions::sound_server() {
            Some(s) => outln!(
                "{}",
                tr(
                    &format!("   Serveur son : {s}. Aucune autorisation à accorder."),
                    &format!("   Sound server: {s}. No permission to grant.")
                )
            )?,
            None => outln!(
                "{}",
                tr(
                    "   ⚠️ Aucun serveur son PulseAudio ou PipeWire joignable (installez pipewire-pulse).",
                    "   ⚠️ No PulseAudio or PipeWire sound server answers (install pipewire-pulse)."
                )
            )?,
        }
        if steno_core::permissions::session_type().as_deref() == Some("wayland") {
            outln!(
                "{}",
                tr(
                    "   Wayland : liez « steno-app --toggle », « --aside » et « --note » à des raccourcis",
                    "   Wayland: bind “steno-app --toggle”, “--aside” and “--note” to custom shortcuts"
                )
            )?;
            outln!(
                "{}\n",
                tr(
                    "   personnalisés (Paramètres → Clavier). Vérification : `steno doctor`.",
                    "   (Settings → Keyboard). To check: `steno doctor`."
                )
            )?;
        } else {
            outln!("{}\n", tr("   Vérification : `steno doctor`.", "   To check: `steno doctor`."))?;
        }
    }

    // 2. Agent
    outln!("{}", tr("2/6 — Agent IA", "2/6 — AI agent"))?;
    let agents = core.detect_agents().await;
    let installed: Vec<_> = agents.iter().filter(|a| a.installed && a.id != "custom").collect();
    for (i, a) in agents.iter().enumerate() {
        outln!(
            "   {}. {:<26} {:<13} {:<12} {}",
            i + 1,
            a.name,
            a.id,
            format!("{:?}", a.support).to_lowercase(),
            if a.installed {
                a.version.clone().unwrap_or_else(|| tr("installé", "installed"))
            } else {
                tr("non installé", "not installed")
            }
        )?;
    }
    let mut s = core.settings();
    let default = installed.first().map(|a| a.id.clone()).unwrap_or_else(|| s.agent.provider.clone());
    let choices: Vec<(&str, &str)> = agents.iter().map(|a| (a.id.as_str(), a.name.as_str())).collect();
    let ids = choices.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
    s.agent.provider = loop {
        let choice =
            ask(&tr("   Agent à utiliser (numéro, nom ou identifiant)", "   Agent to use (number, name or id)"), &default, lang).await?;
        match agent_choice(&choices, &choice) {
            Some(id) => break id.to_string(),
            None => outln!(
                "{}",
                tr(
                    &format!("   ❌ agent inconnu : {choice}. Réponses acceptées : le numéro, le nom ou l'identifiant ({ids})"),
                    &format!("   ❌ unknown agent: {choice}. Accepted answers: the number, the name or the id ({ids})")
                )
            )?,
        }
    };
    // Non-blocking, as in Settings (D-002).
    if let Some(a) = agents.iter().find(|a| a.id == s.agent.provider && a.capabilities.reads_any_file) {
        outln!("{}", disk_read_warning(lang, &a.name))?;
    }
    if let Some(a) = agents.iter().find(|a| a.id == s.agent.provider && a.capabilities.may_write_files) {
        outln!("{}", disk_write_warning(lang, &a.name))?;
    }
    if s.agent.provider == "custom" {
        s.agent.custom_command = ask(
            &tr(
                "   Modèle de commande ({prompt_file}, {model}, {effort}, {run_dir})",
                "   Command template ({prompt_file}, {model}, {effort}, {run_dir})",
            ),
            &s.agent.custom_command,
            lang,
        )
        .await?;
    }
    s = core.save_settings(s)?;
    if yes(&tr("   Tester l'agent maintenant (un petit appel) ?", "   Test the agent now (one small call)?"), true, lang).await? {
        let (ok, msg, ms) = core.test_agent(&s.agent.provider).await?;
        outln!("   {} {msg} ({ms} ms)", if ok { "✅" } else { "❌" })?;
    }
    outln!()?;

    // 3. Dépôts
    outln!(
        "{}",
        tr(
            "3/6 — Dépôts lisibles par l'agent (lecture seule). Laisser vide pour terminer.",
            "3/6 — Repositories the agent can read (read-only). Leave empty to finish."
        )
    )?;
    loop {
        let p = ask(&tr("   Chemin d'un dépôt", "   Path of a repository"), "", lang).await?;
        if p.is_empty() {
            break;
        }
        let path = expand_home(&p, std::env::home_dir().as_deref());
        if !path.is_dir() {
            outln!("{}", tr("   ❌ dossier introuvable", "   ❌ folder not found"))?;
            continue;
        }
        let abs = path.canonicalize()?;
        let label = abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let label = ask(&tr("   Libellé", "   Label"), &label, lang).await?;
        core.db().add_repo(&abs.display().to_string(), &label)?;
        outln!("{}", tr("   ✅ ajouté", "   ✅ added"))?;
    }
    outln!()?;

    // 4. Connecteurs
    outln!("{}", tr("4/6 — Connecteurs (MCP de l'agent)", "4/6 — Connectors (the agent's MCP servers)"))?;
    match core.refresh_connectors().await {
        Ok(list) if list.is_empty() => outln!("{}", tr("   Aucun connecteur détecté.", "   No connector found."))?,
        Ok(list) => {
            for c in list {
                if !c.write_blockable {
                    outln!(
                        "{}",
                        tr(
                            &format!("   ❌ {} : l'agent ne sait pas bloquer ses outils d'écriture, non activable", c.name),
                            &format!("   ❌ {}: the agent cannot block its write tools, cannot be enabled", c.name)
                        )
                    )?;
                    continue;
                }
                let question = tr(
                    &format!("   Activer « {} » ({}) en direct et pour la corrélation ?", c.name, c.status),
                    &format!("   Enable “{}” ({}) live and for correlation?", c.name, c.status),
                );
                let on = yes(&question, false, lang).await?;
                core.db().update_connector(c.id, on, on)?;
            }
        }
        Err(e) => outln!("   ⚠️ {e}")?,
    }
    outln!()?;

    // 5. Mot d'appel
    outln!("{}", tr("5/6 — Mot d'appel", "5/6 — Wake word"))?;
    let mut s = core.settings();
    loop {
        let w = ask(&tr("   Mot d'appel", "   Wake word"), &s.voice.wake_word, lang).await?;
        let c = core.check_wake_word(&w, s.voice.strict)?;
        for e in &c.errors {
            outln!("   ❌ {e}")?;
        }
        for wr in &c.warnings {
            outln!("   {wr}")?;
        }
        if c.errors.is_empty() {
            s.voice.wake_word = w.clone();
            let v = core.generate_variants(&w);
            s.voice.variants = v.accepted.clone();
            let accepted = v.accepted.join(", ");
            outln!("{}", tr(&format!("   Variantes acceptées : {accepted}"), &format!("   Accepted variants: {accepted}")))?;
            for r in &v.rejected {
                outln!(
                    "{}",
                    tr(
                        &format!("   Variante refusée « {} » : {}", r.variant, r.reason),
                        &format!("   Rejected variant “{}”: {}", r.variant, r.reason)
                    )
                )?;
            }
            s.voice.strict = yes(&tr("   Mode strict (« OK <mot> ») ?", "   Strict mode (“OK <word>”)?"), s.voice.strict, lang).await?;
            break;
        }
    }
    outln!(
        "{}\n",
        tr("   Le test vocal se fait dans l'app : Réglages → Voix → Tester.", "   The voice test is in the app: Settings → Voice → Test.")
    )?;

    // 6. Corrélation
    outln!("{}", tr("6/6 — Corrélation avec la codebase et les connecteurs", "6/6 — Correlation with the codebase and the connectors"))?;
    let modes = CorrelationMode::ALL.map(CorrelationMode::as_str);
    s.correlation.mode = loop {
        let m = ask(&format!("{} {}", tr("   Mode :", "   Mode:"), modes.join(" / ")), s.correlation.mode.as_str(), lang).await?;
        match correlation_choice(&m) {
            Some(mode) => break mode,
            None => outln!(
                "{}",
                tr(
                    &format!("   ❌ mode inconnu : {m}. Valeurs acceptées : {}", modes.join(", ")),
                    &format!("   ❌ unknown mode: {m}. Accepted values: {}", modes.join(", "))
                )
            )?,
        }
    };
    core.save_settings(s)?;
    outln!("\n{}", tr("✅ Terminé. Lancez `steno doctor` pour tout vérifier.", "✅ Done. Run `steno doctor` to check everything."))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENTS: [(&str, &str); 3] = [("claude-code", "Claude Code"), ("codex", "Codex"), ("custom", "Commande personnalisée")];

    #[test]
    fn agent_by_number_id_or_name_case_ignored() {
        assert_eq!(agent_choice(&AGENTS, "1"), Some("claude-code"));
        assert_eq!(agent_choice(&AGENTS, " 2 "), Some("codex"));
        assert_eq!(agent_choice(&AGENTS, "Codex"), Some("codex"));
        assert_eq!(agent_choice(&AGENTS, "CLAUDE-CODE"), Some("claude-code"));
        assert_eq!(agent_choice(&AGENTS, "claude code"), Some("claude-code"));
        assert_eq!(agent_choice(&AGENTS, "COMMANDE PERSONNALISÉE"), Some("custom"));
    }

    #[test]
    fn unknown_agent_is_refused() {
        for answer in ["claud", "0", "4", "-1", "", "claude"] {
            assert_eq!(agent_choice(&AGENTS, answer), None, "{answer:?}");
        }
    }

    /// D-008: the write warning names the agent, in the wizard's language, and never asks anything.
    #[test]
    fn write_warning_names_the_agent_in_both_languages() {
        let fr = disk_write_warning("fr", "Antigravity");
        assert!(fr.contains("Antigravity : cet agent peut écrire des fichiers sur votre ordinateur"), "{fr}");
        assert!(fr.contains("réglages de lecture seule de Sténo ne l'en empêchent pas"), "{fr}");
        let en = disk_write_warning("en", "Antigravity");
        assert!(en.contains("Antigravity: this agent can write files on your computer"), "{en}");
        assert!(en.contains("Sténo's read-only settings do not prevent it"), "{en}");
    }

    #[test]
    fn correlation_mode_case_and_separator_ignored() {
        assert_eq!(correlation_choice("Auto"), Some(CorrelationMode::Auto));
        assert_eq!(correlation_choice(" OFF "), Some(CorrelationMode::Off));
        assert_eq!(correlation_choice("on-demand"), Some(CorrelationMode::OnDemand));
        assert_eq!(correlation_choice("On demand"), Some(CorrelationMode::OnDemand));
        for answer in ["automatique", "ondemand", "", "on"] {
            assert_eq!(correlation_choice(answer), None, "{answer:?}");
        }
    }

    #[test]
    fn leading_tilde_is_the_home_folder() {
        let home = Path::new("/home/alice");
        assert_eq!(expand_home("~", Some(home)), home);
        assert_eq!(expand_home("~/", Some(home)), home);
        assert_eq!(expand_home("~/code/booking", Some(home)), home.join("code/booking"));
        // Anything else is kept as typed (`~bob` is another user's home: not expanded).
        assert_eq!(expand_home("~bob/code", Some(home)), Path::new("~bob/code"));
        assert_eq!(expand_home("/srv/code/~/x", Some(home)), Path::new("/srv/code/~/x"));
        assert_eq!(expand_home("code", Some(home)), Path::new("code"));
        assert_eq!(expand_home("~/code", None), Path::new("~/code"));
    }
}
