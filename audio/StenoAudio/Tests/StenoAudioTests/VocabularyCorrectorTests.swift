import XCTest
@testable import StenoAudioKit

final class VocabularyCorrectorTests: XCTestCase {
    private let corrector = VocabularyCorrector(vocabulary: ["Scribe", "Andromède", "ms-booking", "ORION", "API"])

    func testExactMatchIsCaseAndAccentInsensitive() {
        XCTAssertEqual(corrector.correct("scribe cherche les erreurs"), "Scribe cherche les erreurs")
        XCTAssertEqual(corrector.correct("le projet andromede avance"), "le projet Andromède avance")
        XCTAssertEqual(corrector.correct("daily orion"), "daily ORION")
    }

    func testFuzzyMatchKeepsPunctuation() {
        XCTAssertEqual(corrector.correct("Skribe, cherche les logs."), "Scribe, cherche les logs.")
        XCTAssertEqual(corrector.correct("ok scrybe vérifie"), "ok Scribe vérifie")
    }

    func testMultiWordFormsAreJoined() {
        XCTAssertEqual(corrector.correct("le service MS booking plante"), "le service ms-booking plante")
        XCTAssertEqual(corrector.correct("ms - booking"), "ms-booking")
        XCTAssertEqual(corrector.correct("andro mède"), "Andromède")
    }

    func testKeepsTheWordsNextToATerm() {
        let c = VocabularyCorrector(vocabulary: ["Sténo", "Atlas", "Brindille", "Lampadaire"])
        for text in ["Atlas a redémarré cette nuit", "on déploie Atlas à midi", "Sténo a-t-on reçu le devis",
                     "Brindille et Atlas sont à jour", "les erreurs de Brindille de ce matin",
                     "on relance le Lampadaire demain", "Atlas, a priori, tient la charge"] {
            XCTAssertEqual(c.correct(text), text, text)
        }
        // Close misspellings are still fixed, without eating the neighbour either.
        XCTAssertEqual(c.correct("atlass a redémarré"), "Atlas a redémarré")
        XCTAssertEqual(c.correct("la brindile de ce matin"), "la Brindille de ce matin")
        XCTAssertEqual(c.correct("le lampadère et Atlas"), "le Lampadaire et Atlas")
    }

    func testKeepsAnElidedWordNextToATerm() {
        let c = VocabularyCorrector(vocabulary: ["Atlas Nuage"])
        XCTAssertEqual(c.correct("atlas nuag s'allume"), "Atlas Nuage s'allume")
        XCTAssertEqual(c.correct("atlas nuag l’allume"), "Atlas Nuage l’allume")
        XCTAssertEqual(c.correct("Atlas Nuage s'allume"), "Atlas Nuage s'allume")
        XCTAssertEqual(c.correct("atlas nuag s"), "Atlas Nuage s")
    }

    func testLongerEntryContainingAnotherStillMatches() {
        let c = VocabularyCorrector(vocabulary: ["Atlas", "Atlas Cloud", "ms-booking", "booking"])
        XCTAssertEqual(c.correct("atlas clou est en panne"), "Atlas Cloud est en panne")
        XCTAssertEqual(c.correct("le service ms booking"), "le service ms-booking")
        XCTAssertEqual(c.correct("atlas a redémarré"), "Atlas a redémarré")
    }

    func testWindowDoesNotCrossPunctuation() {
        XCTAssertEqual(corrector.correct("ms, booking"), "ms, booking")
    }

    func testTrapWordsAreNeverReplaced() {
        // Mots pièges du plan (§6.2) : jamais transformés en mot d'appel.
        for text in ["le script de déploiement", "la description du ticket", "il s'est inscrit hier",
                     "prescrire une solution", "les scripts tournent", "un scribouillard"] {
            XCTAssertEqual(corrector.correct(text), text, text)
        }
    }

    func testShortEntriesAreIgnored() {
        // « API » (3 lettres) est ignoré : pas de risque sur « j'ai », « api »…
        XCTAssertEqual(corrector.correct("j'ai vu l'api"), "j'ai vu l'api")
    }

    func testAlreadyCanonicalTextIsUnchanged() {
        let text = "Sténo, cherche les erreurs Datadog sur ms-booking depuis hier."
        XCTAssertEqual(corrector.correct(text), text)
    }

    func testEmptyVocabulary() {
        let empty = VocabularyCorrector(vocabulary: [])
        XCTAssertTrue(empty.isEmpty)
        XCTAssertEqual(empty.correct("steno"), "steno")
    }

    func testCompetingTermsPreserveNeighboursAndExactMultiwordMatches() {
        for vocabulary in [["AtlasX", "Atlas"], ["Atlas", "AtlasX"]] {
            let c = VocabularyCorrector(vocabulary: vocabulary)
            for text in ["Atlas a redémarré", "l'Atlas a redémarré", "d’Atlas a redémarré", "Atlas l'allume", "Atlas d'abord"] {
                XCTAssertEqual(c.correct(text), text)
            }
        }
        for vocabulary in [["Atlas Cloud", "Atlas"], ["Atlas", "Atlas Cloud"]] {
            let c = VocabularyCorrector(vocabulary: vocabulary)
            XCTAssertEqual(c.correct("Atlas Cloud a redémarré"), "Atlas Cloud a redémarré")
        }
        let c = VocabularyCorrector(vocabulary: ["Sténo"])
        XCTAssertEqual(c.correct("ste\u{301}no"), "Sténo")
        XCTAssertEqual(c.correct("l'ste\u{301}no, d’ste\u{301}no!"), "l'Sténo, d’Sténo!")
    }

    func testNormalizeAndDistance() {
        XCTAssertEqual(VocabularyCorrector.normalize("Ms-Booking"), "msbooking")
        XCTAssertEqual(VocabularyCorrector.normalize("Éléonore"), "eleonore")
        XCTAssertEqual(VocabularyCorrector.levenshtein(Array("scribe"), Array("script"), limit: 5), 2)
        XCTAssertEqual(VocabularyCorrector.levenshtein(Array("scribe"), Array("skribe"), limit: 5), 1)
        XCTAssertEqual(VocabularyCorrector.levenshtein(Array("abc"), Array("xyzuvw"), limit: 1), 2, "borne dépassée → limit + 1")
        XCTAssertEqual(VocabularyCorrector.maxDistance(forLength: 4), 0)
        XCTAssertEqual(VocabularyCorrector.maxDistance(forLength: 6), 1)
        XCTAssertEqual(VocabularyCorrector.maxDistance(forLength: 9), 2)
    }
}
