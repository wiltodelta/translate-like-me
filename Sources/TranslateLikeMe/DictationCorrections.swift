import Foundation
import Observation

struct DictationResult: Sendable {
    let recognized: String
    let text: String
    var correctable: Bool = false
}

@MainActor
@Observable
final class DictationCorrectionStore {
    static let shared = DictationCorrectionStore()
    var corrections = DictationCorrections.saved {
        didSet { DictationCorrections.saved = corrections }
    }

    func remember(_ written: String, for result: DictationResult) {
        corrections[DictationCorrections.key(for: result.recognized)] = written == result.recognized ? nil : written
    }
}

enum DictationCorrections {
    static var saved: [String: String] {
        get { UserDefaults.standard.dictionary(forKey: "dictationCorrections") as? [String: String] ?? [:] }
        set { UserDefaults.standard.set(newValue, forKey: "dictationCorrections") }
    }

    static func selectedCorrection(_ selection: String?, for result: DictationResult) -> String? {
        guard result.correctable, let phrase = selection?.trimmingCharacters(in: .whitespacesAndNewlines),
              phrase.count <= 120, phrase.rangeOfCharacter(from: .newlines) == nil,
              phrase.unicodeScalars.contains(where: CharacterSet.alphanumerics.contains), phrase != result.text
        else { return nil }
        return phrase
    }

    static func key(for phrase: String) -> String {
        phrase.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            .trimmingCharacters(in: .punctuationCharacters)
            .trimmingCharacters(in: .whitespaces)
            .folding(options: .caseInsensitive, locale: Locale(identifier: "en_US_POSIX"))
    }

    static func result(for text: String, activeSamples: Int, corrections: () -> [String: String]) -> DictationResult {
        // Allow brief multiword commands as well as the subsecond clips that need language rescoring.
        guard activeSamples <= 2 * 16_000, text.unicodeScalars.contains(where: CharacterSet.alphanumerics.contains)
        else { return DictationResult(recognized: text, text: text) }
        return DictationResult(recognized: text, text: corrections()[key(for: text)] ?? text, correctable: true)
    }
}
