//! `steno init` : assistant de premier lancement en ligne de commande (PLAN §14).

use anyhow::Result;
use std::io::Write;
use std::path::{Path, PathBuf};
use steno_core::core::Core;
use steno_core::model::CorrelationMode;

/// Asks a question; an empty answer is `default`. The end of the input stops the wizard (an error)
/// instead of taking the default of every remaining question, test call included.
async fn ask(q: &str, default: &str) -> std::io::Result<String> {
    out!("{q}{} ", if default.is_empty() { String::new() } else { format!(" [{default}]") })?;
    std::io::stdout().flush()?;
    let s = read_line().await?;
    if s.is_empty() {
        outln!()?;
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "entrée terminée : assistant interrompu"));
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

async fn yes(q: &str, default: bool) -> std::io::Result<bool> {
    let a = ask(&format!("{q} ({})", if default { "O/n" } else { "o/N" }), "").await?.to_lowercase();
    Ok(if a.is_empty() { default } else { a.starts_with('o') || a.starts_with('y') })
}

pub(crate) async fn run(core: &Core) -> Result<()> {
    outln!("Bienvenue dans Sténo. Six étapes, toutes modifiables ensuite dans l'app.\n")?;

    // 1. Permissions (macOS) ou son (Linux)
    if cfg!(target_os = "macos") {
        outln!("1/6 — Permissions macOS")?;
        outln!("   Micro, « Enregistrement de l'écran et de l'audio système » et Accessibilité sont")?;
        outln!("   demandés au premier lancement de Steno.app. Vérification : `steno doctor`.\n")?;
    } else {
        outln!("1/6 — Son")?;
        match steno_core::permissions::sound_server() {
            Some(s) => outln!("   Serveur son : {s}. Aucune autorisation à accorder.")?,
            None => outln!("   ⚠️ Aucun serveur son PulseAudio ou PipeWire joignable (installez pipewire-pulse).")?,
        }
        if steno_core::permissions::session_type().as_deref() == Some("wayland") {
            outln!("   Wayland : liez « steno-app --toggle », « --aside » et « --note » à des raccourcis")?;
            outln!("   personnalisés (Paramètres → Clavier). Vérification : `steno doctor`.\n")?;
        } else {
            outln!("   Vérification : `steno doctor`.\n")?;
        }
    }

    // 2. Agent
    outln!("2/6 — Agent IA")?;
    let agents = core.detect_agents().await;
    let installed: Vec<_> = agents.iter().filter(|a| a.installed && a.id != "custom").collect();
    for (i, a) in agents.iter().enumerate() {
        outln!(
            "   {}. {:<26} {:<13} {:<12} {}",
            i + 1,
            a.name,
            a.id,
            format!("{:?}", a.support).to_lowercase(),
            if a.installed { a.version.clone().unwrap_or_else(|| "installé".into()) } else { "non installé".into() }
        )?;
    }
    let mut s = core.settings();
    let default = installed.first().map(|a| a.id.clone()).unwrap_or_else(|| s.agent.provider.clone());
    let choices: Vec<(&str, &str)> = agents.iter().map(|a| (a.id.as_str(), a.name.as_str())).collect();
    let ids = choices.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
    s.agent.provider = loop {
        let choice = ask("   Agent à utiliser (numéro, nom ou identifiant)", &default).await?;
        match agent_choice(&choices, &choice) {
            Some(id) => break id.to_string(),
            None => outln!("   ❌ agent inconnu : {choice}. Réponses acceptées : le numéro, le nom ou l'identifiant ({ids})")?,
        }
    };
    if s.agent.provider == "custom" {
        s.agent.custom_command =
            ask("   Modèle de commande ({prompt_file}, {model}, {effort}, {run_dir})", &s.agent.custom_command).await?;
    }
    s = core.save_settings(s)?;
    if yes("   Tester l'agent maintenant (un petit appel) ?", true).await? {
        let (ok, msg, ms) = core.test_agent(&s.agent.provider).await?;
        outln!("   {} {msg} ({ms} ms)", if ok { "✅" } else { "❌" })?;
    }
    outln!()?;

    // 3. Dépôts
    outln!("3/6 — Dépôts lisibles par l'agent (lecture seule). Laisser vide pour terminer.")?;
    loop {
        let p = ask("   Chemin d'un dépôt", "").await?;
        if p.is_empty() {
            break;
        }
        let path = expand_home(&p, std::env::home_dir().as_deref());
        if !path.is_dir() {
            outln!("   ❌ dossier introuvable")?;
            continue;
        }
        let abs = path.canonicalize()?;
        let label = abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let label = ask("   Libellé", &label).await?;
        core.db().add_repo(&abs.display().to_string(), &label)?;
        outln!("   ✅ ajouté")?;
    }
    outln!()?;

    // 4. Connecteurs
    outln!("4/6 — Connecteurs (MCP de l'agent)")?;
    match core.refresh_connectors().await {
        Ok(list) if list.is_empty() => outln!("   Aucun connecteur détecté.")?,
        Ok(list) => {
            for c in list {
                if !c.write_blockable {
                    outln!("   ❌ {} : l'agent ne sait pas bloquer ses outils d'écriture, non activable", c.name)?;
                    continue;
                }
                let on = yes(&format!("   Activer « {} » ({}) en direct et pour la corrélation ?", c.name, c.status), false).await?;
                core.db().update_connector(c.id, on, on)?;
            }
        }
        Err(e) => outln!("   ⚠️ {e}")?,
    }
    outln!()?;

    // 5. Mot d'appel
    outln!("5/6 — Mot d'appel")?;
    let mut s = core.settings();
    loop {
        let w = ask("   Mot d'appel", &s.voice.wake_word).await?;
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
            outln!("   Variantes acceptées : {}", v.accepted.join(", "))?;
            for r in &v.rejected {
                outln!("   Variante refusée « {} » : {}", r.variant, r.reason)?;
            }
            s.voice.strict = yes("   Mode strict (« OK <mot> ») ?", s.voice.strict).await?;
            break;
        }
    }
    outln!("   Le test vocal se fait dans l'app : Réglages → Voix → Tester.\n")?;

    // 6. Corrélation
    outln!("6/6 — Corrélation avec la codebase et les connecteurs")?;
    let modes = CorrelationMode::ALL.map(CorrelationMode::as_str);
    s.correlation.mode = loop {
        let m = ask(&format!("   Mode : {}", modes.join(" / ")), s.correlation.mode.as_str()).await?;
        match correlation_choice(&m) {
            Some(mode) => break mode,
            None => outln!("   ❌ mode inconnu : {m}. Valeurs acceptées : {}", modes.join(", "))?,
        }
    };
    core.save_settings(s)?;
    outln!("\n✅ Terminé. Lancez `steno doctor` pour tout vérifier.")?;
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
