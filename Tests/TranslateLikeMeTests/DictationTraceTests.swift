import XCTest
@testable import TranslateLikeMe

final class DictationTraceTests: XCTestCase {
    func testSaveKeepsTheRecordingBesideWhatEachStepReturned() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("tlm-trace-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let audio = root.appendingPathComponent("capture.wav")
        try Data("audio".utf8).write(to: audio)
        let directory = root.appendingPathComponent("debug")
        var trace = DictationTrace(model: "fluid-speech-pro")
        trace.outcome = .recognized
        trace.raw = ["гит статус"]
        trace.text = "git status"

        trace.save(audio: audio, to: directory)
        trace.save(audio: audio, to: directory, date: .now.addingTimeInterval(1))

        let saved = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .sorted { $0.path < $1.path }
        XCTAssertEqual(saved.map(\.pathExtension), ["json", "wav", "json", "wav"])
        XCTAssertEqual(saved[0].deletingPathExtension(), saved[1].deletingPathExtension())
        XCTAssertEqual(try Data(contentsOf: saved[1]), Data("audio".utf8))
        let record = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: saved[0])) as? [String: Any])
        let kept = try XCTUnwrap(record["trace"] as? [String: Any])
        XCTAssertEqual(kept["outcome"] as? String, "recognized")
        XCTAssertEqual(kept["raw"] as? [String], ["гит статус"])
        XCTAssertEqual(kept["text"] as? String, "git status")
        let mode = try FileManager.default.attributesOfItem(atPath: directory.path)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o700)
    }
}
