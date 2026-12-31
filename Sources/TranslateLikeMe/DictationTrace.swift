import Foundation
import os

// What one recognition heard and returned at each step, for diagnosing recognition quality.
// Collected always, kept only while the hidden `dictationDebug` default is on.
struct DictationTrace: Encodable, Sendable {
    enum Outcome: String, Encodable { case failed, silent, noSpeech, recognized }

    var outcome = Outcome.failed
    var model: String
    var languages: [String] = []
    var vocabulary = ""
    // 16 kHz samples: the detector's speech bounds and how much of them is speech.
    var speechStart: Int?
    var speechEnd: Int?
    var activeSamples: Int?
    // The model's own text, then after cleanup and vocabulary, then after saved corrections.
    var raw: [String] = []
    var recognized = ""
    var text = ""

    private struct Record: Encodable {
        let date: Date
        let appVersion: String
        let trace: DictationTrace
    }

    static func saveIfEnabled(_ trace: DictationTrace, audio: URL) {
        if UserDefaults.standard.bool(forKey: "dictationDebug") { trace.save(audio: audio) }
    }

    static var directory: URL {
        URL.applicationSupportDirectory
            .appending(components: Bundle.main.bundleIdentifier ?? "TranslateLikeMe", "DictationDebug")
    }

    // Keeps the untouched recording beside its trace. Never fails a dictation.
    func save(audio: URL, to directory: URL = Self.directory, date: Date = .now) {
        do {
            let files = FileManager.default
            try files.createDirectory(at: directory, withIntermediateDirectories: true,
                                      attributes: [.posixPermissions: 0o700])
            let style = Date.ISO8601FormatStyle(timeSeparator: .omitted, includingFractionalSeconds: true,
                                                timeZone: .current)
            let base = directory.appending(component: date.formatted(style))
            try files.copyItem(at: audio, to: base.appendingPathExtension("wav"))
            let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
            encoder.dateEncodingStrategy = .iso8601
            try encoder.encode(Record(date: date, appVersion: version, trace: self))
                .write(to: base.appendingPathExtension("json"), options: .atomic)
        } catch {
            Logger.app("dictation").error("Dictation debug recording not saved: \(error, privacy: .public)")
        }
    }
}
