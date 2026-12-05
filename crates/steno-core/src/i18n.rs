//! Langue des textes produits par le cœur (notifications, comptes rendus, réponses de l'agent).
//! L'interface a sa propre traduction ; ici, seulement ce que le cœur rédige ou affiche.

use crate::core::Inner;

/// Texte dans la langue des réglages (`fr` ou `en`).
pub fn tr(lang: &str, fr: &str, en: &str) -> String {
    if lang == "en" { en.to_string() } else { fr.to_string() }
}

impl Inner {
    /// Langue effective (`fr` ou `en`).
    pub(crate) fn lang(&self) -> &'static str {
        self.settings().lang()
    }

    /// Texte dans la langue des réglages.
    pub(crate) fn tr(&self, fr: &str, en: &str) -> String {
        tr(self.lang(), fr, en)
    }
}

/// Consigne de langue ajoutée aux demandes à l'agent (réponses en direct, récapitulatifs,
/// historique, corrélation). Vide en français, langue des consignes.
pub(crate) fn answer_language(lang: &str) -> &'static str {
    if lang == "en" { "\n\n**Langue** : réponds en anglais (la première ligne reste `TL;DR: …`).\n" } else { "" }
}

/// The procedure's section headings (`agent/playbooks/compte-rendu.md`), French then English. The
/// English one is the stable marker of a summary written in another language (#230).
pub(crate) const REPORT_HEADINGS: [(&str, &str); 9] = [
    ("En bref", "Summary"),
    ("Changements importants", "Important changes"),
    ("Depuis la dernière fois", "Since last time"),
    ("Décisions", "Decisions"),
    ("Actions", "Actions"),
    ("Questions ouvertes", "Open questions"),
    ("Points techniques", "Technical points"),
    ("Recherches faites", "Searches during the meeting"),
    ("Mes notes", "My notes"),
];

/// Consigne de langue et titres du compte rendu en anglais.
pub(crate) fn report_language(lang: &str) -> std::borrow::Cow<'static, str> {
    if lang != "en" && lang != "fr" && !lang.is_empty() {
        // Another language set on the project: same structure, headings translated, each followed
        // by its English heading in a comment so that Sténo can read the summary back (#230).
        let markers = REPORT_HEADINGS.iter().map(|(_, en)| format!("`<!-- {en} -->`")).collect::<Vec<_>>().join(", ");
        return format!(
            "\n\n**Langue** : rédige tout le compte rendu dans la langue de code ISO 639-1 « {lang} », \
             en traduisant aussi les titres de la procédure. Termine chaque titre `##` de la procédure par \
             son repère anglais en commentaire HTML, sur la même ligne et tel quel : \
             `## <titre traduit> <!-- Summary -->`. Le lecteur ne le voit pas ; Sténo s'en sert pour relire \
             le compte rendu. Repères : {markers}. Le bloc ```json``` final ne change pas."
        )
        .into();
    }
    if lang == "en" {
        "\n\n**Langue** : rédige tout le compte rendu en anglais, avec ces titres à la place des titres \
         français de la procédure : `## Summary`, `## ⚠️ Important changes` (si besoin), `## Since last time` (si besoin), `## Decisions`, \
         `## Actions — who / what / due` (puces `- **Who** — what — due`), `## Open questions`, \
         `## Technical points`, `## Searches during the meeting`, `## My notes`. Le bloc ```json``` final ne change pas."
            .into()
    } else {
        "".into()
    }
}

/// Titres anglais équivalents d'un titre de section français (pour lire un compte rendu
/// rédigé dans l'une ou l'autre langue).
pub(crate) fn heading_aliases(fr: &str) -> &'static [&'static str] {
    match crate::text::normalize(fr).as_str() {
        n if n.starts_with("en bref") => &["Summary", "TL;DR"],
        n if n.starts_with("changements importants") => &["Important changes"],
        n if n.starts_with("depuis la derniere fois") => &["Since last time"],
        n if n.starts_with("decisions") => &["Decisions"],
        n if n.starts_with("actions") => &["Actions"],
        n if n.starts_with("questions ouvertes") => &["Open questions"],
        n if n.starts_with("points techniques") => &["Technical points", "Technical topics"],
        n if n.starts_with("recherches faites") => &["Searches during the meeting", "Searches"],
        n if n.starts_with("mes notes") => &["My notes"],
        n if n.starts_with("liens avec le code") => &["Links to code and tools"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titres_equivalents() {
        assert_eq!(heading_aliases("Décisions"), &["Decisions"]);
        assert_eq!(heading_aliases("Points techniques"), &["Technical points", "Technical topics"]);
        assert!(heading_aliases("Autre").is_empty());
        assert_eq!(tr("en", "Bonjour", "Hello"), "Hello");
        assert_eq!(tr("fr", "Bonjour", "Hello"), "Bonjour");
        assert!(report_language("en").contains("## Summary"));
        let de = report_language("de");
        assert!(de.contains("« de »"), "another project language: headings translated");
        assert!(de.contains("`## <titre traduit> <!-- Summary -->`"), "each heading keeps its marker: {de}");
        assert!(report_language("fr").is_empty());
        assert!(answer_language("fr").is_empty());
    }
}
