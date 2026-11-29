//! Interface language from a language code or the system locale.

/// `fr` pour un code de langue français ou sans langue réelle (`C`, `POSIX`, vide), `en` pour
/// toute autre langue.
pub(crate) fn lang_from_code(code: &str) -> &'static str {
    let c = code.trim().to_lowercase();
    let base: String = c.chars().take_while(|ch| ch.is_ascii_alphabetic()).collect();
    if base == "fr" || base.len() < 2 || base == "posix" { "fr" } else { "en" }
}

/// Langue du système, `fr` ou `en` : préférences de l'utilisateur sur macOS, variables de
/// langue (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`) ailleurs.
pub(crate) fn system_lang() -> &'static str {
    static L: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let from_env = std::env::var("LANG").unwrap_or_default();
            let mac = std::process::Command::new("/usr/bin/defaults")
                .args(["read", "-g", "AppleLanguages"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .unwrap_or_default();
            let first = mac.split(['"', ',', '(', ')', '\n', ' ']).find(|w| w.len() >= 2).unwrap_or(&from_env).to_lowercase();
            let pick = if first.is_empty() { from_env.to_lowercase() } else { first };
            lang_from_code(&pick)
        }
        #[cfg(not(target_os = "macos"))]
        {
            lang_from_env(|k| std::env::var(k).ok())
        }
    })
}

/// Langue d'après les variables de langue POSIX, dans l'ordre de priorité de gettext :
/// `LANGUAGE` (liste « fr:en », première entrée), `LC_ALL`, `LC_MESSAGES`, `LANG`.
#[cfg_attr(target_os = "macos", allow(dead_code, reason = "macOS reads the language from the system preferences"))]
pub(crate) fn lang_from_env(get: impl Fn(&str) -> Option<String>) -> &'static str {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let v = get(key).unwrap_or_default();
        let first = v.split(':').map(str::trim).find(|x| !x.is_empty()).unwrap_or("");
        if !first.is_empty() {
            return lang_from_code(first);
        }
    }
    lang_from_code("")
}
