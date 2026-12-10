// Spelled-out acronyms and letters said on their own, for every acronym (not only the
// vocabulary's): « une p d f » → « une PDF », « le P.D.F. est prêt » → « le PDF est prêt »,
// « le plan b » → « le plan B ». Runs before `VocabularyCorrector`, which can then set the
// casing (« r o p a » → « ROPA » → « RoPA »). Same rules and tests as `normalize_letters` in
// the Linux sidecar (crates/steno-audio-common/src/filters.rs).
//
// Only single ASCII letters count (« à », « ô » are words). Guards:
// - « a » and « y » are words in French and English, and the meeting's `language` adds its own
//   one-letter words (`wordLetters`: Portuguese « o projeto e o prazo », Italian
//   « tu e i colleghi », Spanish « uno o dos », Dutch « kunt u dat sturen » are unchanged). In a
//   spoken run, such word letters are only letters between two other letters
//   (« il y a b et c » → « il y a B et C », « le p d f a été envoyé » → « le PDF a été envoyé »,
//   « une a p i » is left as is); alone, only after a label word and before a pause or
//   « et »/« ou » (« l'option a. » → « l'option A. », « le plan a été validé » is unchanged), or
//   paired with another letter (« a ou b » → « A ou B »);
// - after an elided article, a run may start with « a » or « y » (« l'a g » → « l'AG »,
//   « l'A.P.I. » → « l'API »), as long as it has another letter (« il l'a vu », « il l'y a mis »
//   are unchanged);
// - a letter glued to something else is left alone: elisions (« l'API », « j'ai »), hyphenated
//   words (« e-mail », « a-t-il »), symbols (« n° », « C++ », « Q&A »), file names (« main.c »);
// - a letter right after a number is a unit (« 12 h 30 », « 3 m », « 5 p.m. »);
// - a letter followed by a dot and a lowercase word is an abbreviation (« p. ex. »), and
//   « i.e. » / « e.g. » are kept.

import Foundation

enum SpelledLetters {
    typealias Token = VocabularyCorrector.Token

    /// `language`: the meeting's spoken language (ISO code), nil when the core did not send one.
    static func normalize(_ text: String, language: String?) -> String {
        let words = wordLetters(for: language)
        let tokens = VocabularyCorrector.tokenize(text)
        var result = ""
        var cursor = text.startIndex
        var i = 0
        while i < tokens.count {
            guard isLetter(tokens[i], in: text) else {
                i += 1
                continue
            }
            // Longest run of letters separated by spaces, dots or hyphens.
            var run = [i]
            var last = i
            while last + 2 < tokens.count,
                  isLetter(tokens[last + 2], in: text),
                  joinsLetters(String(text[tokens[last + 1].range])) {
                last += 2
                run.append(last)
            }
            i = last + 1
            if let edit = edit(run, tokens: tokens, in: text, words: words) {
                result += text[cursor..<edit.range.lowerBound]
                result += edit.replacement
                cursor = edit.range.upperBound
            }
        }
        result += text[cursor...]
        return result
    }

    /// Single letters that are also words of the meeting's language (ISO 639-1 code, region
    /// ignored), lowercase: « a » and « y » in every language, as without a language (older core),
    /// plus Spanish « e o u » (and, or), Italian « e i o » (and, the, or), Portuguese « e o »
    /// (and, the), Dutch « u » (you). German has none of its own. Same lists as `word_letters`
    /// in the Linux sidecar.
    static func wordLetters(for language: String?) -> Set<Character> {
        let code = (language ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            .split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map { $0.lowercased() } ?? ""
        switch code {
        case "es": return ["a", "e", "o", "u", "y"]
        case "it": return ["a", "e", "i", "o", "y"]
        case "pt": return ["a", "e", "o", "y"]
        case "nl": return ["a", "u", "y"]
        default: return ["a", "y"]
        }
    }

    /// Words after which a lone « a » or « y » is a label (« plan a », « options a et b »), normalized.
    static let labels: Set<String> = [
        // French
        "plan", "option", "type", "classe", "categorie", "niveau", "version", "etape", "lettre", "annexe", "partie",
        "colonne", "batiment", "escalier", "porte", "zone", "groupe", "equipe", "lot", "scenario", "variante", "cas",
        "point", "phase", "piste", "section", "salle", "bloc", "aile", "hall", "voie", "rang", "rangee", "serie",
        "modele", "format", "note", "grade", "priorite", "offre", "formule", "profil", "axe", "critere", "hypothese",
        "solution",
        // English
        "class", "step", "letter", "appendix", "part", "column", "building", "gate", "group", "team", "case", "room",
        "block", "wing", "row", "series", "model", "priority", "track", "tier", "level", "variant", "offer", "profile",
        "criterion",
    ]

    /// Words that keep a lone « a » or « y » a letter when they follow it (« l'option a ou la b »).
    static let links: Set<String> = ["et", "ou", "ni", "contre", "puis", "vs", "versus", "and", "or", "nor", "then"]

    /// Dotted runs that are not acronyms.
    static let dottedExceptions: Set<String> = ["ie", "eg", "am", "pm"]

    private static let opening = "([{«\"“‹"
    private static let closing = ",;:!?…)]}»\"”›"

    /// A single ASCII letter.
    private static func isLetter(_ t: Token, in text: String) -> Bool {
        let s = text[t.range]
        guard t.isWord, s.count == 1, let c = s.first else { return false }
        return c.isASCII && c.isLetter
    }

    /// A single letter that is also a word (« a », « y », and the language's `wordLetters`).
    private static func isWordLetter(_ t: Token, in text: String, _ words: Set<Character>) -> Bool {
        let s = text[t.range]
        guard s.count == 1, let c = s.first, c.isASCII else { return false }
        return words.contains(Character(c.lowercased()))
    }

    private static func isBlank(_ s: String) -> Bool {
        !s.isEmpty && s.allSatisfy(\.isWhitespace)
    }

    private static func joinsLetters(_ sep: String) -> Bool {
        sep == "." || sep == "-" || isBlank(sep)
    }

    /// Word token `k - 2` when only spaces separate it from token `k`.
    private static func wordBefore(_ k: Int, _ tokens: [Token], _ text: String) -> Int? {
        guard k >= 2, isBlank(String(text[tokens[k - 1].range])), tokens[k - 2].isWord else { return nil }
        return k - 2
    }

    /// Word token `k + 2` when only spaces separate it from token `k`.
    private static func wordAfter(_ k: Int, _ tokens: [Token], _ text: String) -> Int? {
        guard k + 2 < tokens.count, isBlank(String(text[tokens[k + 1].range])), tokens[k + 2].isWord else { return nil }
        return k + 2
    }

    private static func normalized(_ word: Substring, in list: Set<String>) -> Bool {
        let n = VocabularyCorrector.normalize(String(word))
        if list.contains(n) { return true }
        return (n.hasSuffix("s") || n.hasSuffix("x")) && list.contains(String(n.dropLast()))
    }

    /// Lone « a » / « y » used as a letter: paired with a following letter through a link
    /// (« a ou b »), or followed by a pause or a link and preceded by a label word
    /// (« l'option a. ») or by a letter and a link (« b ou a. », but not « le b et a relancé »).
    private static func wordLetterIsLabel(_ k: Int, _ tokens: [Token], _ text: String, _ words: Set<Character>) -> Bool {
        let isLink = { (w: Int) in normalized(text[tokens[w].range], in: links) }
        let isPlainLetter = { (w: Int) in isLetter(tokens[w], in: text) && !isWordLetter(tokens[w], in: text, words) }
        var pairedAfter = false
        if let link = wordAfter(k, tokens, text), isLink(link), let other = wordAfter(link, tokens, text) {
            pairedAfter = isPlainLetter(other)
        }
        var pairedBefore = false
        if let link = wordBefore(k, tokens, text), isLink(link), let other = wordBefore(link, tokens, text) {
            pairedBefore = isPlainLetter(other)
        }
        let labelled = wordBefore(k, tokens, text).map { normalized(text[tokens[$0].range], in: labels) } ?? false
        let after = tokens[k].range.upperBound
        let pause = after == text.endIndex || text[after] == "." || closing.contains(text[after])
            || (wordAfter(k, tokens, text).map(isLink) ?? false)
        return pairedAfter || ((labelled || pairedBefore) && pause)
    }

    /// The replacement for a run of letters, or nil to leave it.
    private static func edit(_ run: [Int], tokens: [Token], in text: String, words: Set<Character>)
        -> (range: Range<String.Index>, replacement: String)? {
        func tokenText(_ k: Int) -> String { String(text[tokens[k].range]) }
        func sepAfter(_ k: Int) -> String { tokenText(k + 1) }
        let inner = run.dropLast()
        let explicit = run.count > 1 && inner.allSatisfy { sepAfter($0) == "." || sepAfter($0) == "-" }
        let dotted = explicit && inner.allSatisfy { sepAfter($0) == "." }
        // « l'a g », « l'A.P.I. »: an acronym after an elided article.
        let elidedRun = run[0] >= 2 && ["'", "’"].contains(tokenText(run[0] - 1))
            && ["l", "L", "d", "D"].contains(tokenText(run[0] - 2))
        let span: [Int]
        if explicit {
            let joined = run.map { tokenText($0).lowercased() }.joined()
            if dottedExceptions.contains(joined) { return nil }
            span = run
        } else {
            // Spoken run: word letters at either end are words (« il y a b », « p d f a été »),
            // except at the start right after an elided article, where they need another letter
            // (« l'a g » → « l'AG », but « il l'a vu », « il l'y a mis »).
            let lead = elidedRun ? 0 : run.prefix(while: { isWordLetter(tokens[$0], in: text, words) }).count
            let trail = run.dropFirst(lead).reversed().prefix(while: { isWordLetter(tokens[$0], in: text, words) }).count
            let core = Array(run[lead..<(run.count - trail)])
            if elidedRun && core.allSatisfy({ isWordLetter(tokens[$0], in: text, words) }) { return nil }
            if let first = core.first, let last = core.last {
                let blankEdges = (lead == 0 || isBlank(tokenText(first - 1)))
                    && (trail == 0 || isBlank(sepAfter(last)))
                // « une a p i »: maybe an acronym, maybe not.
                if !blankEdges || (lead > 0 && core.count > 1) { return nil }
                span = core
            } else if run.count == 1 {
                // A lone « a » or « y »; « y a » is never a run.
                span = run
            } else {
                return nil
            }
        }
        guard let first = span.first, let last = span.last else { return nil }
        let start = tokens[first].range.lowerBound
        var end = tokens[last].range.upperBound
        let elided = elidedRun && first == run[0]
        if !elided && start > text.startIndex {
            let before = text[text.index(before: start)]
            if !before.isWhitespace && !opening.contains(before) { return nil }
        }
        // A unit after a number: « 12 h 30 », « 3 m ».
        if let w = wordBefore(first, tokens, text), tokenText(w).allSatisfy({ $0.isASCII && $0.isNumber }) {
            return nil
        }
        var dropDot = false
        if end < text.endIndex {
            let c = text[end]
            if c == "." {
                let afterDot = text.index(after: end)
                if afterDot < text.endIndex {
                    let c2 = text[afterDot]
                    if closing.contains(c2) {
                        dropDot = dotted
                    } else if c2.isWhitespace {
                        if let next = text[afterDot...].first(where: { !$0.isWhitespace }), next.isLowercase {
                            // « p. ex. »: an abbreviation; « le P.D.F. est prêt »: the acronym's dot.
                            if span.count == 1 { return nil }
                            dropDot = dotted
                        }
                    } else {
                        // « main.c », « c.-à-d. »
                        return nil
                    }
                }
            } else if !c.isWhitespace && !closing.contains(c) {
                return nil
            }
        }
        if span.count == 1 {
            if isWordLetter(tokens[first], in: text, words) && !wordLetterIsLabel(first, tokens, text, words) { return nil }
            let letter = tokenText(first)
            let upper = letter.uppercased()
            return upper == letter ? nil : (start..<end, upper)
        }
        let replacement = span.map { tokenText($0).uppercased() }.joined()
        if dropDot { end = text.index(after: end) }
        return (start..<end, replacement)
    }
}
