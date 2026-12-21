import XCTest
@testable import TranslateLikeMe

final class DictationCorrectionsTests: XCTestCase {
    func testEditMustChangeOnlyTheInsertedPhrase() {
        let result = DictationResult(recognized: "Комет и пуш.", text: "Комет и пуш.", correctable: true)
        let span = DictationEditSpan(prefix: "✅ A\n", suffix: "\nB")
        XCTAssertEqual(span.replacement(in: "✅ A\nКоммит и пуш.\nB"), "Коммит и пуш.")
        XCTAssertNil(span.replacement(in: "✅ C\nКоммит и пуш.\nB"))
        XCTAssertNil(span.replacement(in: "✅ A\nКоммит и пуш.\nC"))
        XCTAssertNil(span.correction(from: "Комет и пуш. Потом тесты.", for: result))
        XCTAssertNil(span.correction(from: "КОМЕТ И ПУШ!", for: result))
    }

    func testConfirmedCorrectionUsesWholeShortTranscriptAndRetainsOriginal() {
        let corrections = ["комет и пуш": "Коммит и пуш", "коммит и пуш": "git push"]
        let result = DictationCorrections.result(for: "«КОМЕТ  И ПУШ!»", activeSamples: 24_000) { corrections }
        XCTAssertEqual(result.text, "Коммит и пуш")
        XCTAssertEqual(result.recognized, "«КОМЕТ  И ПУШ!»")
        XCTAssertTrue(result.correctable)

        let other = DictationCorrections.result(for: "Комет и пуш сейчас.", activeSamples: 24_000) { corrections }
        XCTAssertEqual(other.text, "Комет и пуш сейчас.")
        XCTAssertTrue(other.correctable)
    }

    func testSelectedCorrectionRequiresOneShortChangedPhrase() {
        let result = DictationResult(recognized: "Комет и пуш.", text: "Комет и пуш.", correctable: true)
        XCTAssertEqual(DictationCorrections.selectedCorrection("  Коммит и пуш.\n", for: result), "Коммит и пуш.")
        XCTAssertNil(DictationCorrections.selectedCorrection("Комет и пуш.", for: result))
        XCTAssertNil(DictationCorrections.selectedCorrection("Коммит и пуш.\nПродолжай.", for: result))
        XCTAssertNil(DictationCorrections.selectedCorrection(nil, for: result))
    }

    func testLongSpeechAndEmptyTranscriptsAreIneligible() {
        let result = DictationCorrections.result(for: "Да.", activeSamples: 32_001) {
            XCTFail("Ineligible speech must skip correction lookup")
            return ["да": "Нет."]
        }
        XCTAssertEqual(result.text, "Да.")
        XCTAssertFalse(result.correctable)

        let empty = DictationCorrections.result(for: "…", activeSamples: 8_000) {
            XCTFail("Punctuation alone cannot be corrected")
            return [:]
        }
        XCTAssertFalse(empty.correctable)
    }
}
