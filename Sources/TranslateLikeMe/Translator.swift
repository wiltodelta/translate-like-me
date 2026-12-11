import Foundation
import os

private let log = Logger.app("translation")

struct LimitReachedError: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
}

struct RustTranslatorErrorDTO: Decodable, Sendable {
    let kind: String
    let name: String?
    let message: String?
    let status: Int32?
    let provider: Provider?
    let code: Int32?
}

enum TranslatorError: LocalizedError, Equatable {
    case binaryNotFound(String)
    case empty
    case failed(String)
    case exitedWithStatus(Int32)
    case unrecognizedFormat
    case antigravityNoResult
    case antigravityEmptyError
    case timedOut
    case outputTooLarge
    case io(Int32)
    case notSignedIn(Provider)

    var errorDescription: String? {
        switch self {
        case .notSignedIn(let provider):
            provider.notSignedInHint
        case .binaryNotFound(let name):
            String(localized: """
                Couldn't find the '\(name)' command-line tool. Install it and sign in, then try again.
                """, comment: "The placeholder is a command, such as claude")
        case .empty:
            String(localized: "The translation engine returned no text.")
        case .failed(let message):
            message
        case .exitedWithStatus(let status):
            String(localized: "Engine exited with status \(status).",
                   comment: "The placeholder is a process exit code")
        case .unrecognizedFormat:
            String(localized: """
                The CLI response format was not recognized. Update the command-line tool and try again.
                """)
        case .antigravityNoResult:
            String(localized: "The Antigravity CLI returned no result.")
        case .antigravityEmptyError:
            String(localized: "The Antigravity CLI reported an error.")
        case .timedOut:
            String(localized: "The engine took too long to respond. Try again.")
        case .outputTooLarge:
            String(localized: "The engine returned too much output. Try a smaller selection.")
        case .io:
            String(localized: "Couldn't communicate with the engine. Try again.")
        }
    }

    private static let fixedErrors: [String: TranslatorError] = [
        "empty": .empty,
        "unrecognizedFormat": .unrecognizedFormat,
        "antigravityNoResult": .antigravityNoResult,
        "antigravityEmptyError": .antigravityEmptyError,
        "timedOut": .timedOut,
        "outputTooLarge": .outputTooLarge
    ]

    static func decode(from dto: RustTranslatorErrorDTO) -> Error {
        if let fixed = fixedErrors[dto.kind] { return fixed }
        switch dto.kind {
        case "limitReached":
            return LimitReachedError(message: dto.message ?? "")
        case "notSignedIn":
            return TranslatorError.notSignedIn(dto.provider ?? .anthropic)
        case "binaryNotFound":
            return TranslatorError.binaryNotFound(dto.name ?? "")
        case "exitedWithStatus":
            return TranslatorError.exitedWithStatus(dto.status ?? 1)
        case "io":
            return TranslatorError.io(dto.code ?? 5)
        case "cancelled":
            return CancellationError()
        default:
            return TranslatorError.failed(dto.message ?? "")
        }
    }
}

enum Translator {
    private struct PromptReply: Decodable { let prompt: String }
    private struct EchoReply: Decodable { let isEcho: Bool }
    private struct TextReply: Decodable, Sendable {
        let text: String?
        let translatorError: RustTranslatorErrorDTO?
    }

    private static func unwrap(_ reply: TextReply) throws -> String {
        if let errDTO = reply.translatorError {
            throw TranslatorError.decode(from: errDTO)
        }
        guard let text = reply.text else { throw TranslatorError.empty }
        return text
    }

    static func translate(
        _ text: String,
        pair: LanguagePair,
        provider: Provider = Settings.provider,
        onPolishing: PolishingStarted? = nil
    ) async throws -> String {
        let polish = Settings.resultPolishingEnabled
        let result: String
        if provider.usesCLI {
            result = try await run(system: systemPrompt(pair: pair), text: text, provider: provider)
        } else {
            result = try await translateLocally(text, pair: pair) {
                try await run(system: $0, text: text, provider: .local)
            }
        }
        return try await ResultPolishing.apply(to: result, enabled: polish, onStart: onPolishing)
    }

    static func translateLocally(
        _ text: String,
        pair: LanguagePair,
        complete: (String) async throws -> String
    ) async throws -> String {
        let result = try await complete(systemPrompt(pair: pair))
        guard isEcho(result, of: text) else { return result }
        log.notice("Local translation echoed its input; asking again with the pair reversed")
        var reversed = pair
        (reversed.first, reversed.second) = (pair.second, pair.first)
        return try await complete(systemPrompt(pair: reversed))
    }

    static func isEcho(_ result: String, of text: String) -> Bool {
        let reply: EchoReply? = try? FFIBridge.callDict("translator.isEcho", [
            "result": result, "source": text
        ])
        return reply?.isEcho ?? false
    }

    static func rewrite(_ text: String, preset: RewritePreset, onPolishing: PolishingStarted? = nil)
        async throws -> String {
        let polish = Settings.resultPolishingEnabled
        let system = Rewrite.systemPrompt(preset: preset)
        let result = try await run(system: system, text: text, provider: Settings.provider)
        return try await ResultPolishing.apply(to: result, enabled: polish, onStart: onPolishing)
    }

    private static func run(system: String, text: String, provider: Provider) async throws -> String {
        guard provider.usesCLI else {
            let raw = try await LocalEngine.shared.complete(
                system: system, text: text, model: Settings.localModel
            )
            return try cleaned(raw)
        }
        let reply: TextReply = try await FFIBridge.callAsyncDict("cli.run", [
            "provider": provider.rawValue,
            "system": system,
            "text": text
        ])
        return try unwrap(reply)
    }

    static func systemPrompt(pair: LanguagePair) -> String {
        struct Params: Encodable { let pair: LanguagePair }
        return (try? FFIBridge.call("translator.systemPrompt", params: Params(pair: pair)) as PromptReply)?.prompt
            ?? ""
    }

    static func cleaned(_ raw: String) throws -> String {
        let reply: TextReply = try FFIBridge.callDict("translator.cleaned", ["raw": raw])
        return try unwrap(reply)
    }

    static func toolEnvironment(adding extra: [String: String] = [:]) -> [String: String] {
        struct Reply: Decodable { let env: [String: String] }
        let reply: Reply? = try? FFIBridge.callDict("translator.toolEnvironment", ["adding": extra])
        return reply?.env ?? [:]
    }
}
