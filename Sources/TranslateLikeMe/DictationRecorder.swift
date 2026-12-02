import AVFoundation
import CTlmFFI
import Foundation
import os

@MainActor
protocol DictationRecording: AnyObject {
    var onEnd: ((Bool) -> Void)? { get set }
    var level: Double { get }
    var isListening: Bool { get }
    var trailingQuiet: TimeInterval { get }
    func requestPermission() async -> Bool
    func useInput(_ uid: String?)
    func warmUp(rebuild: Bool)
    func coolDown()
    func start() throws
    func stop() throws -> Task<URL, Error>
    func discard()
    func shutdown()
}

private final class CaptureEndedBox: @unchecked Sendable {
    let onEnded: @Sendable (Bool) -> Void
    init(_ onEnded: @escaping @Sendable (Bool) -> Void) { self.onEnded = onEnded }
}

private let captureEndedTrampoline: TlmCaptureEndedFn = { rawCtx, ok in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<CaptureEndedBox>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    box.onEnded(ok)
}

private final class CaptureStopFuture: @unchecked Sendable {
    private let lock = OSAllocatedUnfairLock<(String?, CheckedContinuation<String, Never>?)>(
        initialState: (nil, nil)
    )

    func complete(_ json: String) {
        let cont = lock.withLock { state -> CheckedContinuation<String, Never>? in
            if let existing = state.1 {
                state.1 = nil
                return existing
            }
            state.0 = json
            return nil
        }
        cont?.resume(returning: json)
    }

    func awaitResult() async -> String {
        await withCheckedContinuation { cont in
            let ready = lock.withLock { state -> String? in
                if let json = state.0 {
                    state.0 = nil
                    return json
                }
                state.1 = cont
                return nil
            }
            if let ready { cont.resume(returning: ready) }
        }
    }
}

private let captureStopTrampoline: TlmCompletionFn = { rawCtx, rawPtr in
    guard rawCtx != 0 else { return }
    let future = Unmanaged<CaptureStopFuture>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeRetainedValue()
    future.complete(rawPtr.map { String(cString: $0) } ?? "{}")
}

private final class ActiveCaptureHandle: @unchecked Sendable {
    let generation: UInt64
    let ptr: UnsafeMutableRawPointer

    init(generation: UInt64, ptr: UnsafeMutableRawPointer) {
        self.generation = generation
        self.ptr = ptr
    }

    deinit {
        tlm_capture_request_free(ptr)
    }
}

@MainActor
final class DictationRecorder: DictationRecording {
    private var workerPtr: UnsafeMutableRawPointer?
    private var active: ActiveCaptureHandle?
    private var generation: UInt64 = 0
    var onEnd: ((Bool) -> Void)?

    init() {
        let bridgePtr = AppEdition.current == .appStore ? BridgeClient.shared.ensureHandle() : nil
        workerPtr = tlm_capture_worker_create(bridgePtr)
    }

    func requestPermission() async -> Bool {
        struct PermReply: Decodable, Sendable { let granted: Bool }
        let reply: PermReply? = try? await FFIBridge.callAsyncDict("mic.requestPermission", [:])
        return reply?.granted ?? false
    }

    func useInput(_ uid: String?) {
        guard let workerPtr else { return }
        if let uid {
            uid.withCString { tlm_capture_worker_use_input(workerPtr, $0) }
        } else {
            tlm_capture_worker_use_input(workerPtr, nil)
        }
    }

    func warmUp(rebuild: Bool) {
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized,
              let workerPtr else { return }
        tlm_capture_worker_prepare(workerPtr, rebuild)
    }

    func coolDown() {
        if let workerPtr { tlm_capture_worker_release(workerPtr) }
    }

    func start() throws {
        discard()
        guard let workerPtr else { throw DictationError.microphone }
        generation &+= 1
        let expectedGeneration = generation
        let box = Unmanaged.passRetained(CaptureEndedBox { [weak self] success in
            Task { @MainActor [weak self] in
                guard let self, self.active?.generation == expectedGeneration else { return }
                self.onEnd?(success)
            }
        })
        let ctx = UInt(bitPattern: box.toOpaque())
        guard let reqPtr = tlm_capture_worker_start(
            workerPtr, ctx, captureEndedTrampoline, ffiReleaseObjectTrampoline
        ) else {
            throw DictationError.microphone
        }
        active = ActiveCaptureHandle(generation: expectedGeneration, ptr: reqPtr)
    }

    private func pollDouble(
        _ query: (UnsafeMutableRawPointer, UnsafeMutablePointer<Double>) -> Void
    ) -> Double {
        guard let reqPtr = active?.ptr else { return 0 }
        var value: Double = 0
        query(reqPtr, &value)
        return value
    }

    var level: Double { pollDouble { tlm_capture_request_status($0, $1, nil, nil) } }
    var isListening: Bool {
        guard let reqPtr = active?.ptr else { return false }
        var listening = false
        tlm_capture_request_status(reqPtr, nil, &listening, nil)
        return listening
    }
    var trailingQuiet: TimeInterval { pollDouble { tlm_capture_request_status($0, nil, nil, $1) } }

    func stop() throws -> Task<URL, Error> {
        guard let workerPtr, let handle = active else { throw DictationError.microphone }
        active = nil
        tlm_capture_request_end(handle.ptr)
        onEnd = nil
        let future = CaptureStopFuture()
        let ctx = UInt(bitPattern: Unmanaged.passRetained(future).toOpaque())
        tlm_capture_worker_stop_async(
            workerPtr,
            handle.ptr,
            ctx,
            captureStopTrampoline
        )
        return Task {
            let rawJSON = await future.awaitResult()
            guard let data = rawJSON.data(using: .utf8),
                  let top = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ok = top["ok"] as? [String: Any] else {
                throw DictationError.microphone
            }
            if let path = ok["path"] as? String {
                return URL(fileURLWithPath: path)
            }
            if ok["dictationError"] as? String == "cancelled" {
                throw CancellationError()
            }
            throw DictationError.microphone
        }
    }

    func discard() {
        onEnd = nil
        guard let handle = active else { return }
        active = nil
        tlm_capture_request_end(handle.ptr)
        if let workerPtr {
            tlm_capture_worker_discard(workerPtr, handle.ptr)
        }
    }

    func shutdown() {
        onEnd = nil
        if let handle = active {
            tlm_capture_request_end(handle.ptr)
            active = nil
        }
        if let ptr = workerPtr {
            workerPtr = nil
            tlm_capture_worker_shutdown_and_free(ptr)
        }
    }
}

final class DictationAudioFile: @unchecked Sendable {
    let format: AVAudioFormat
    private let ptr: UnsafeMutableRawPointer

    init(url: URL, format: AVAudioFormat, maximumDuration: TimeInterval = 300) throws {
        guard format.commonFormat == .pcmFormatFloat32, !format.isInterleaved else {
            throw DictationError.microphone
        }
        let created = url.path.withCString { cPath in
            tlm_audio_sink_create(cPath, format.sampleRate, format.channelCount, maximumDuration)
        }
        guard let created else { throw DictationError.microphone }
        self.format = format
        self.ptr = created
    }

    deinit {
        tlm_audio_sink_free(ptr)
    }

    var level: Double {
        var value: Double = 0
        tlm_audio_sink_status(ptr, &value, nil, nil)
        return value
    }

    var isListening: Bool {
        var listening = false
        tlm_audio_sink_status(ptr, nil, &listening, nil)
        return listening
    }

    var trailingQuiet: TimeInterval {
        var quiet: Double = 0
        tlm_audio_sink_status(ptr, nil, nil, &quiet)
        return quiet
    }

    func append(_ buffer: AVAudioPCMBuffer) -> Bool? {
        guard buffer.format == format, let data = buffer.floatChannelData else {
            let code = tlm_audio_sink_append(ptr, 0, 0, nil, 0)
            return code == 0 ? nil : false
        }
        let frames = Int(buffer.frameLength)
        guard frames > 0 else { return nil }
        let channels = Int(format.channelCount)
        let code = withUnsafeTemporaryAllocation(of: UnsafePointer<Float>?.self, capacity: channels) { buf in
            for idx in 0..<channels {
                buf[idx] = UnsafePointer(data[idx])
            }
            return tlm_audio_sink_append(ptr, format.sampleRate, format.channelCount, buf.baseAddress, frames)
        }
        return code == 0 ? nil : (code > 0)
    }

    func finish() throws {
        let status = tlm_audio_sink_finish(ptr)
        guard status == 0 else { throw DictationError.fromStatusCode(status) }
    }
}
