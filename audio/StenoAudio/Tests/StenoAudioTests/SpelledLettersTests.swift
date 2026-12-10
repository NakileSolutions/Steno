import XCTest
@testable import StenoAudioKit

// Same cases as the Linux sidecar's tests (crates/steno-audio-common/src/filters.rs).
final class SpelledLettersTests: XCTestCase {
    func testSpelledOutAcronymsAreJoined() {
        for (text, expected) in [
            ("on envoie une p d f demain", "on envoie une PDF demain"),
            ("on envoie une P D F demain", "on envoie une PDF demain"),
            ("le P.D.F. est prêt", "le PDF est prêt"),
            ("le P.D.F., puis le reste", "le PDF, puis le reste"),
            ("on envoie le p.d.f.", "on envoie le PDF."),
            ("on envoie le p.d.f. Ensuite on verra", "on envoie le PDF. Ensuite on verra"),
            ("la p-d-f est prête", "la PDF est prête"),
            ("la c i est verte", "la CI est verte"),
            ("le p d f a été envoyé", "le PDF a été envoyé"),
            ("le x y z tourne", "le XYZ tourne"),
            ("l'A.P.I. répond", "l'API répond"),
            ("l'a g a lieu demain", "l'AG a lieu demain"),
            ("l’a p i répond", "l’API répond"),
            ("la date d'a g", "la date d'AG"),
            ("une A.P.I. répond", "une API répond"),
            ("we use the s q l database", "we use the SQL database"),
        ] {
            XCTAssertEqual(SpelledLetters.normalize(text, language: nil), expected, text)
        }
    }

    func testLettersSaidOnTheirOwnAreUppercased() {
        for (text, expected) in [
            ("on passe au plan b", "on passe au plan B"),
            ("le bâtiment c, au fond", "le bâtiment C, au fond"),
            ("il y a b et c", "il y a B et C"),
            ("l'option a.", "l'option A."),
            ("les options a et b", "les options A et B"),
            ("entre a ou b", "entre A ou B"),
            ("le plan b ou a.", "le plan B ou A."),
            ("la lettre « g »", "la lettre « G »"),
            ("le plan b a été validé", "le plan B a été validé"),
            ("on a corrigé le b et a relancé", "on a corrigé le B et a relancé"),
            ("i think so", "I think so"),
        ] {
            XCTAssertEqual(SpelledLetters.normalize(text, language: nil), expected, text)
        }
    }

    func testWordsAndGluedLettersAreLeftAlone() {
        for text in [
            "il y a deux tickets",
            "Y a pas de souci",
            "il a fini hier",
            "il l'a vu hier, on l'a, enfin",
            "il l'y a mis",
            "le plan a été validé",
            "l'équipe a décidé",
            "une a p i publique",
            "l'API répond, j'ai vu, c'est bon, qu'il vienne, d'accord",
            "l’API répond, j’ai vu",
            "a-t-il fini ? Sténo a-t-on reçu",
            "envoie un e-mail",
            "le n° 12",
            "en C++ ou en C#",
            "la session Q&A",
            "regarde main.c et c.-à-d. le reste",
            "rendez-vous à 12 h 30, à 3 m du mur, en 5 s",
            "at 5 p.m. today",
            "p. ex. demain",
            "i.e. demain, e.g. lundi",
            "la MR 482 et le PDF",
            "J. Martin est là",
            "www.x.com",
            "",
        ] {
            XCTAssertEqual(SpelledLetters.normalize(text, language: nil), text, text)
        }
    }

    func testOneLetterWordsOfTheMeetingLanguageAreLeftAlone() {
        for (language, text) in [
            ("pt", "o projeto e o prazo"),
            ("pt", "a equipe e a cliente"),
            ("pt-BR", "o projeto e o prazo"),
            ("it", "tu e i colleghi"),
            ("it", "o domani o mai"),
            ("es", "uno o dos"),
            ("es", "siete u ocho"),
            ("es", "Pedro e Inés"),
            ("ES", "uno o dos"),
            ("nl", "kunt u dat sturen"),
            ("nl", "dat is 't plan"),
            ("fr", "il y a deux tickets"),
            ("en", "a plan for today"),
        ] {
            XCTAssertEqual(SpelledLetters.normalize(text, language: language), text, "\(language): \(text)")
        }
    }

    func testSpelledAcronymsStillWorkInEveryLanguage() {
        for (language, text, expected) in [
            ("pt", "o arquivo p d f e o prazo", "o arquivo PDF e o prazo"),
            ("pt", "o plano b", "o plano B"),
            ("it", "la c d n e i server", "la CDN e i server"),
            ("es", "el s q l o el p d f", "el SQL o el PDF"),
            ("nl", "kunt u de p d f sturen", "kunt u de PDF sturen"),
            ("de", "die p d f ist fertig", "die PDF ist fertig"),
            ("fr", "on envoie une P D F demain", "on envoie une PDF demain"),
            ("fr", "il y a b et c", "il y a B et C"),
            ("en", "i think so", "I think so"),
        ] {
            XCTAssertEqual(SpelledLetters.normalize(text, language: language), expected, "\(language): \(text)")
        }
    }

    func testVocabularySetsTheCasingOfSpelledAcronyms() {
        let corrector = VocabularyCorrector(vocabulary: ["RoPA"])
        XCTAssertEqual(corrector.correct(SpelledLetters.normalize("la r o p a est à jour", language: nil)), "la RoPA est à jour")
    }
}
