//! Interface language from a language code or the system locale.

/// `fr` pour un code de langue français ou sans langue réelle (`C`, `POSIX`, vide), `en` pour
/// toute autre langue.
pub(crate) fn lang_from_code(code: &str) -> &'static str {
    let c = code.trim().to_lowercase();
    let base: String = c.chars().take_while(|ch| ch.is_ascii_alphabetic()).collect();
    if base == "fr" || base.len() < 2 || base == "posix" { "fr" } else { "en" }
}

/// System language, `fr` or `en`: on macOS the `LANGUAGE` variable (never set by Finder or
/// Terminal: only on purpose), then the user's preferences, then `LANG`; on Windows the language
/// variables when one is set (on purpose: Windows sets none), then the user's locale
/// (`GetUserDefaultLocaleName`); elsewhere the language variables (`LANGUAGE`, `LC_ALL`,
/// `LC_MESSAGES`, `LANG`).
pub(crate) fn system_lang() -> &'static str {
    static L: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let preferences = || {
                crate::paths::command("/usr/bin/defaults")
                    .args(["read", "-g", "AppleLanguages"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                    .unwrap_or_default()
            };
            macos_lang(|k| std::env::var(k).ok(), preferences)
        }
        #[cfg(windows)]
        {
            windows_lang(|k| std::env::var(k).ok(), || crate::win32::user_locale_name().unwrap_or_default())
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            lang_from_env(|k| std::env::var(k).ok())
        }
    })
}

/// First language of a `LANGUAGE` list (`fr:en`).
fn first_language(list: &str) -> Option<&str> {
    list.split(':').map(str::trim).find(|x| !x.is_empty())
}

/// Language on macOS; `preferences` gives the output of `defaults read -g AppleLanguages`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only macOS has system language preferences"))]
pub(crate) fn macos_lang(get: impl Fn(&str) -> Option<String>, preferences: impl FnOnce() -> String) -> &'static str {
    let chosen = get("LANGUAGE").unwrap_or_default();
    if let Some(first) = first_language(&chosen) {
        return lang_from_code(first);
    }
    match preferences().split(['"', ',', '(', ')', '\n', ' ']).find(|w| w.len() >= 2) {
        Some(first) => lang_from_code(first),
        None => lang_from_code(&get("LANG").unwrap_or_default()),
    }
}

/// Langue d'après les variables de langue POSIX, dans l'ordre de priorité de gettext :
/// `LANGUAGE` (liste « fr:en », première entrée), `LC_ALL`, `LC_MESSAGES`, `LANG`.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code, reason = "macOS and Windows read the language from the system preferences"))]
pub(crate) fn lang_from_env(get: impl Fn(&str) -> Option<String>) -> &'static str {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let v = get(key).unwrap_or_default();
        if let Some(first) = first_language(&v) {
            return lang_from_code(first);
        }
    }
    lang_from_code("")
}

/// Language on Windows: the first language variable set (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`,
/// `LANG`), else `locale`, the user's locale name (`fr-FR`, `en-US`).
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows has a locale name to read"))]
pub(crate) fn windows_lang(get: impl Fn(&str) -> Option<String>, locale: impl FnOnce() -> String) -> &'static str {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(first) = first_language(&get(key).unwrap_or_default()) {
            return lang_from_code(first);
        }
    }
    lang_from_code(&locale())
}
