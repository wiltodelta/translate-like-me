import CTlmFFI
import Foundation
import os

public struct FFIError: LocalizedError, Sendable, Equatable {
    public let message: String

    public init(_ message: String) {
        self.message = message
    }

    public var errorDescription: String? { message }
}

private struct FFIEnvelope<T: Decodable>: Decodable {
    let ok: T?
    let error: String?

    private enum CodingKeys: String, CodingKey {
        case ok, error
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        error = try container.decodeIfPresent(String.self, forKey: .error)
        if container.contains(.ok) {
            ok = try container.decode(T.self, forKey: .ok)
        } else {
            ok = nil
        }
    }
}

private final class AsyncCallContext: @unchecked Sendable {
    let progress: (@Sendable (Double) -> Void)?
    let finish: @Sendable (String) -> Void

    init(progress: (@Sendable (Double) -> Void)?, finish: @escaping @Sendable (String) -> Void) {
        self.progress = progress
        self.finish = finish
    }
}

private let asyncProgressTrampoline: TlmProgressFn = { rawCtx, fraction in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<AsyncCallContext>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    box.progress?(fraction)
}

private let asyncCompletionTrampoline: TlmCompletionFn = { rawCtx, rawPtr in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<AsyncCallContext>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeRetainedValue()
    let json = rawPtr.map { String(cString: $0) } ?? #"{"error":"empty async response"}"#
    box.finish(json)
}

public let ffiReleaseObjectTrampoline: TlmReleaseCtxFn = { rawCtx in
    guard rawCtx != 0 else { return }
    Unmanaged<AnyObject>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!).release()
}

public enum FFIBridge {
    public static func call<Result: Decodable>(_ method: String) throws -> Result {
        try callRawJSON(method, paramsJSON: "{}")
    }

    public static func call<Params: Encodable, Result: Decodable>(
        _ method: String,
        params: Params
    ) throws -> Result {
        let data = try JSONEncoder().encode(params)
        let json = String(data: data, encoding: .utf8) ?? "{}"
        return try callRawJSON(method, paramsJSON: json)
    }

    public static func callDict<Result: Decodable>(
        _ method: String,
        _ dict: [String: Any]
    ) throws -> Result {
        let data = try JSONSerialization.data(withJSONObject: dict)
        let json = String(data: data, encoding: .utf8) ?? "{}"
        return try callRawJSON(method, paramsJSON: json)
    }

    public static func callVoid(_ method: String, _ dict: [String: Any] = [:]) throws {
        struct Ack: Decodable {}
        _ = try callDict(method, dict) as Ack
    }

    public static func callRawJSON<Result: Decodable>(
        _ method: String,
        paramsJSON: String
    ) throws -> Result {
        let rawPtr: UnsafeMutablePointer<CChar>? = method.withCString { methodCStr in
            paramsJSON.withCString { paramsCStr in
                tlm_core_call(methodCStr, paramsCStr)
            }
        }
        guard let rawPtr else {
            throw FFIError("Null response from tlm_core_call(\(method))")
        }
        defer { tlm_string_free(rawPtr) }
        return try decodeEnvelope(String(cString: rawPtr), method: method)
    }

    public static func callAsync<Params: Encodable, Result: Decodable & Sendable>(
        _ method: String,
        params: Params,
        progress: (@Sendable (Double) -> Void)? = nil
    ) async throws -> Result {
        let data = try JSONEncoder().encode(params)
        let paramsJSON = String(data: data, encoding: .utf8) ?? "{}"
        return try await callAsyncRaw(method, paramsJSON: paramsJSON, progress: progress)
    }

    public static func callAsyncDict<Result: Decodable & Sendable>(
        _ method: String,
        _ dict: [String: Any],
        progress: (@Sendable (Double) -> Void)? = nil
    ) async throws -> Result {
        let data = try JSONSerialization.data(withJSONObject: dict)
        let paramsJSON = String(data: data, encoding: .utf8) ?? "{}"
        return try await callAsyncRaw(method, paramsJSON: paramsJSON, progress: progress)
    }

    public static func callAsyncRaw<Result: Decodable & Sendable>(
        _ method: String,
        paramsJSON: String,
        progress: (@Sendable (Double) -> Void)? = nil
    ) async throws -> Result {
        let rawEnvelope = try await performCancellable(progress: progress) { ctx, doneCb in
            method.withCString { mPtr in
                paramsJSON.withCString { pPtr in
                    tlm_async_call(mPtr, pPtr, ctx, asyncProgressTrampoline, doneCb)
                }
            }
        }
        return try decodeEnvelope(rawEnvelope, method: method)
    }

    public static func runCancellableCompletion(
        start: @Sendable (UInt, @escaping TlmCompletionFn) -> UInt64
    ) async throws -> [String: Any] {
        let rawEnvelope = try await performCancellable(progress: nil, start: start)
        guard let data = rawEnvelope.data(using: .utf8),
              let top = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw FFIError("Invalid async JSON response")
        }
        if let err = top["error"] as? String {
            throw FFIError(err)
        }
        return (top["ok"] as? [String: Any]) ?? [:]
    }

    private static func performCancellable(
        progress: (@Sendable (Double) -> Void)?,
        start: @Sendable (UInt, @escaping TlmCompletionFn) -> UInt64
    ) async throws -> String {
        try Task.checkCancellation()
        let taskHolder = OSAllocatedUnfairLock<UInt64>(initialState: 0)
        let rawEnvelope: String = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                let box = AsyncCallContext(progress: progress) { json in
                    continuation.resume(returning: json)
                }
                let ctx = UInt(bitPattern: Unmanaged.passRetained(box).toOpaque())
                let taskID = start(ctx, asyncCompletionTrampoline)
                taskHolder.withLock { $0 = taskID }
                if Task.isCancelled && taskID != 0 {
                    tlm_task_cancel(taskID)
                }
            }
        } onCancel: {
            let id = taskHolder.withLock { $0 }
            if id != 0 { tlm_task_cancel(id) }
        }
        try Task.checkCancellation()
        return rawEnvelope
    }

    private static func decodeEnvelope<Result: Decodable>(_ raw: String, method: String) throws -> Result {
        let data = Data(raw.utf8)
        let envelope = try JSONDecoder().decode(FFIEnvelope<Result>.self, from: data)
        if let err = envelope.error {
            throw FFIError(err)
        }
        guard let value = envelope.ok else {
            throw FFIError("Missing ok payload from \(method)")
        }
        return value
    }
}
