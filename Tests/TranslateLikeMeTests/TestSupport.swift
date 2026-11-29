import Foundation
import XCTest
@testable import TranslateLikeMe

struct TestSubprocessOutput: Sendable {
    let stdout: String
    let stderr: String
    let status: Int32
}

func runTestSubprocess(
    binary: String,
    arguments: [String],
    environment: [String: String],
    timeoutSeconds: TimeInterval = 10
) throws -> TestSubprocessOutput {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: binary)
    process.arguments = arguments
    process.environment = environment
    let outPipe = Pipe()
    let errPipe = Pipe()
    process.standardOutput = outPipe
    process.standardError = errPipe
    try process.run()
    let deadline = Date().addingTimeInterval(timeoutSeconds)
    while process.isRunning && Date() < deadline {
        Thread.sleep(forTimeInterval: 0.02)
    }
    if process.isRunning {
        process.terminate()
    }
    process.waitUntilExit()
    let outData = outPipe.fileHandleForReading.readDataToEndOfFile()
    let errData = errPipe.fileHandleForReading.readDataToEndOfFile()
    return TestSubprocessOutput(
        stdout: String(data: outData, encoding: .utf8) ?? "",
        stderr: String(data: errData, encoding: .utf8) ?? "",
        status: process.terminationStatus
    )
}

extension XCTestCase {
    // Points `variable` (CODEX_HOME, GROK_HOME, CLAUDE_CONFIG_DIR) at a throwaway
    // directory holding `file`, so a test never reads the real machine's CLI files.
    func withConfigDir(_ variable: String, file: String, contents: String?, _ body: () throws -> Void) rethrows {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("harness-\(UUID().uuidString)")
        let url = dir.appendingPathComponent(file)
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        if let contents { try? contents.write(to: url, atomically: true, encoding: .utf8) }
        setenv(variable, dir.path, 1)
        defer {
            unsetenv(variable)
            try? FileManager.default.removeItem(at: dir)
        }
        try body()
    }
}
