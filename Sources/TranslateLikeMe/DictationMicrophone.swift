import CoreAudio
import Foundation
import Observation

struct DictationMicrophone: Codable, Hashable, Sendable {
    let uid: String
    let name: String

    static func resolve(_ preferred: String?) -> AudioDeviceID? {
        struct ResolveReply: Decodable { let device: UInt32? }
        var params: [String: Any] = [:]
        if let preferred { params["preferred"] = preferred }
        let reply: ResolveReply? = try? FFIBridge.callDict("platform.micResolve", params)
        return reply?.device
    }
}

@MainActor
@Observable
final class DictationMicrophones {
    private struct MicrophonesReply: Decodable {
        let available: [DictationMicrophone]
        let automaticName: String?
    }

    static let shared = DictationMicrophones()
    private(set) var available: [DictationMicrophone] = []
    private(set) var automaticName: String?
    @ObservationIgnored private let listener: AudioObjectPropertyListenerBlock = { _, _ in
        MainActor.assumeIsolated { DictationMicrophones.shared.refresh() }
    }

    private init() {
        refresh()
        for selector in [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultInputDevice] {
            var address = AudioObjectPropertyAddress(
                mSelector: selector,
                mScope: kAudioObjectPropertyScopeGlobal,
                mElement: kAudioObjectPropertyElementMain
            )
            AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &address, .main, listener)
        }
    }

    func refresh() {
        guard let reply: MicrophonesReply = try? FFIBridge.call("platform.microphones") else { return }
        if reply.available != available { available = reply.available }
        if reply.automaticName != automaticName { automaticName = reply.automaticName }
    }
}
