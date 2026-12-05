//! `steno init` : assistant de premier lancement en ligne de commande (PLAN §14).

use anyhow::Result;
use std::io::Write;
use steno_core::core::Core;
use steno_core::model::CorrelationMode;

fn ask(q: &str, default: &str) -> std::io::Result<String> {
    out!("{q}{} ", if default.is_empty() { String::new() } else { format!(" [{default}]") })?;
    std::io::stdout().flush()?;
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    let s = s.trim().to_string();
    Ok(if s.is_empty() { default.to_string() } else { s })
}

fn yes(q: &str, default: bool) -> std::io::Result<bool> {
    let a = ask(&format!("{q} ({})", if default { "O/n" } else { "o/N" }), "")?.to_lowercase();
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
            "   {}. {:<24} {:<12} {}",
            i + 1,
            a.name,
            format!("{:?}", a.support).to_lowercase(),
            if a.installed { a.version.clone().unwrap_or_else(|| "installé".into()) } else { "non installé".into() }
        )?;
    }
    let mut s = core.settings();
    let default = installed.first().map(|a| a.id.clone()).unwrap_or_else(|| s.agent.provider.clone());
    let choice = ask("   Agent à utiliser (identifiant)", &default)?;
    if agents.iter().any(|a| a.id == choice) {
        s.agent.provider = choice.clone();
    }
    if choice == "custom" {
        s.agent.custom_command = ask("   Modèle de commande ({prompt_file}, {model}, {effort}, {run_dir})", &s.agent.custom_command)?;
    }
    s = core.save_settings(s)?;
    if yes("   Tester l'agent maintenant (un petit appel) ?", true)? {
        let (ok, msg, ms) = core.test_agent(&s.agent.provider).await?;
        outln!("   {} {msg} ({ms} ms)", if ok { "✅" } else { "❌" })?;
    }
    outln!()?;

    // 3. Dépôts
    outln!("3/6 — Dépôts lisibles par l'agent (lecture seule). Laisser vide pour terminer.")?;
    loop {
        let p = ask("   Chemin d'un dépôt", "")?;
        if p.is_empty() {
            break;
        }
        let path = std::path::Path::new(&p);
        if !path.is_dir() {
            outln!("   ❌ dossier introuvable")?;
            continue;
        }
        let abs = path.canonicalize()?;
        let repo_path = abs.display().to_string();
        let existing = core.db().list_repos()?.into_iter().find(|r| r.path == repo_path);
        let fallback_label = abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let default_label = existing.as_ref().map(|r| r.label.as_str()).unwrap_or(&fallback_label);
        let label = ask("   Libellé", default_label)?;
        let mut repo = core.db().add_repo(&repo_path, &label)?;
        if repo.label != label {
            repo.label = label;
            core.db().update_repo(&repo)?;
        }
        if existing.is_some() {
            outln!("   ↪ dépôt déjà dans la liste")?;
        } else {
            outln!("   ✅ ajouté")?;
        }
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
                let on = yes(&format!("   Activer « {} » ({}) en direct et pour la corrélation ?", c.name, c.status), false)?;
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
        let w = ask("   Mot d'appel", &s.voice.wake_word)?;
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
            s.voice.strict = yes("   Mode strict (« OK <mot> ») ?", s.voice.strict)?;
            break;
        }
    }
    outln!("   Le test vocal se fait dans l'app : Réglages → Voix → Tester.\n")?;

    // 6. Corrélation
    outln!("6/6 — Corrélation avec la codebase et les connecteurs")?;
    let m = ask("   Mode : off / on_demand / auto", s.correlation.mode.as_str())?;
    if let Some(mode) = CorrelationMode::parse(&m) {
        s.correlation.mode = mode;
    }
    core.save_settings(s)?;
    outln!("\n✅ Terminé. Lancez `steno doctor` pour tout vérifier.")?;
    Ok(())
}
