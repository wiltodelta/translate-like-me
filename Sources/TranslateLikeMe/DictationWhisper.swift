import Accelerate
import Foundation
@preconcurrency import MLX
@preconcurrency import WhisperKit

// Own the non-Sendable MLX model and all array operations in one actor.
actor DictationWhisper {
    private var network: WhisperNetwork?
    private let tokenizer: any WhisperTokenizer
    private let rules: DictationWhisperDecoding

    init(root: URL, tokenizer folder: URL) async throws {
        guard MLXKernels.use() else { throw DictationError.notReady }
        tokenizer = try await ModelUtilities.loadTokenizer(for: .largev3, tokenizerFolder: folder)
        rules = DictationWhisperDecoding(special: tokenizer.specialTokens)
        defer { MLXKernels.clearCache() }
        let loaded = try WhisperNetwork(root: root)
        try Task.checkCancellation()
        // The first pass builds the GPU pipelines; silence pays for it here.
        var session = WhisperNetwork.Session(loaded.encode([Float](repeating: 0, count: 16_000)[...]))
        let special = tokenizer.specialTokens
        _ = loaded.decode([special.startOfTranscriptToken, special.englishToken, special.transcribeToken], in: &session)
        _ = loaded.decode([special.endToken], in: &session)
        network = loaded
    }

    func unload() {
        network = nil
        MLXKernels.clearCache()
    }

    func transcribe(_ samples: [Float], preference: DictationLanguagePreference,
                    vocabulary: DictationVocabulary, isShortUtterance: Bool) throws -> [String] {
        guard let network else { throw DictationError.notReady }
        defer { MLXKernels.clearCache() }
        let special = tokenizer.specialTokens
        let glossary = vocabulary.whisperPromptTokens(using: tokenizer)
            .map { [special.startOfPreviousToken] + $0 } ?? []
        var language: Int?
        var texts: [String] = []
        var start = 0
        // A remainder under a second holds no speech of its own, only an invitation to invent some.
        while start == 0 || samples.count - start >= 16_000 {
            try Task.checkCancellation()
            let audio = network.encode(samples[start...])
            let spoken = language ?? detectLanguage(network, audio, preference: preference, isShort: isShortUtterance)
            language = spoken
            let result = try decode(
                network, audio, prompt: [special.startOfTranscriptToken, spoken, special.transcribeToken],
                glossary: glossary, shortTerms: isShortUtterance ? vocabulary.terms : nil
            )
            let window = rules.window(of: result.tokens)
            if !result.isSilence { texts.append(text(of: window.tokens)) }
            start += window.advance
        }
        return texts.filter { !$0.isEmpty }
    }

    private func text(of tokens: [Int]) -> String {
        tokenizer.decode(tokens: tokens.filter { $0 < tokenizer.specialTokens.endToken })
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func detectLanguage(_ network: WhisperNetwork, _ audio: WhisperNetwork.Audio,
                                preference: DictationLanguagePreference, isShort: Bool) -> Int {
        var session = WhisperNetwork.Session(audio)
        let scores = network.decode([tokenizer.specialTokens.startOfTranscriptToken], in: &session)[0]
        let codes = Dictionary(uniqueKeysWithValues: tokenizer.allLanguageTokens.map {
            (tokenizer.decode(tokens: [$0]).trimmingSpecialTokenCharacters(), $0)
        })
        let preferred = Set(preference.resolvedCodes(supported: Set(codes.keys)).compactMap { codes[$0] })
        let weight = isShort ? DictationLanguagePreference.shortWhisperLogWeight : DictationLanguagePreference.logWeight
        func score(_ token: Int) -> Float { scores[token] + (preferred.contains(token) ? weight : 0) }
        return tokenizer.allLanguageTokens.max { score($0) < score($1) } ?? tokenizer.specialTokens.englishToken
    }

    // Whisper's own recovery: decode greedily, and only a repetitive or improbable
    // result again at a rising temperature. The reference keeps the last attempt;
    // a short word with a glossary never reaches the threshold, and its last
    // attempt is noise, so the best one wins here.
    private func attempt(
        _ network: WhisperNetwork, _ audio: WhisperNetwork.Audio, prompt: [Int]
    ) throws -> DictationWhisperDecoding.Attempt {
        var opened = WhisperNetwork.Session(audio)
        // The first of the three newest is the start of the transcript, where silence is scored.
        let opening = network.decode(prompt, in: &opened, last: 3)
        var best = try sample(network, opened, opening: opening, temperature: 0)
        for step in 1...5 where !best.isSilence && (best.isRepetitive || best.isImprobable) {
            let next = try sample(network, opened, opening: opening, temperature: Float(step) * 0.2)
            if next.beats(best) { best = next }
        }
        return best
    }

    private func decode(
        _ network: WhisperNetwork, _ audio: WhisperNetwork.Audio, prompt: [Int],
        glossary: [Int], shortTerms: [String]?
    ) throws -> DictationWhisperDecoding.Attempt {
        var result = try attempt(network, audio, prompt: glossary + prompt)
        // A glossary outweighs a word or two of speech and pulls them into its own
        // script, or is recited whole. Unless the result holds exactly one of its
        // terms, the more probable words win.
        if let shortTerms, !glossary.isEmpty, !rules.isOneTerm(text(of: result.tokens), of: shortTerms) {
            let plain = try attempt(network, audio, prompt: prompt)
            if plain.beats(result) { result = plain }
        }
        return result
    }

    private func sample(
        _ network: WhisperNetwork, _ opened: WhisperNetwork.Session, opening: [[Float]], temperature: Float
    ) throws -> DictationWhisperDecoding.Attempt {
        let special = tokenizer.specialTokens
        var session = opened
        let noSpeech = exp(opening[0][special.noSpeechToken] - DictationWhisperDecoding.logSum(opening[0]))
        var scores = opening[2]
        var tokens: [Int] = [], total: Float = 0
        while true {
            rules.constrain(&scores, after: tokens)
            let next: Int
            if temperature == 0 {
                next = Int(vDSP.indexOfMaximum(scores).0)
            } else {
                let noisy = scores.map {
                    $0 / temperature - log(-log(Float.random(in: Float.leastNormalMagnitude..<1)))
                }
                next = Int(vDSP.indexOfMaximum(noisy).0)
            }
            total += scores[next] - DictationWhisperDecoding.logSum(scores)
            if next == special.endToken { break }
            tokens.append(next)
            if tokens.count == 224 { break }
            try Task.checkCancellation()
            scores = network.decode([next], in: &session)[0]
        }
        return .init(tokens: tokens, logProbability: total / Float(tokens.count + 1), noSpeech: noSpeech,
                     isRepetitive: TextUtilities.compressionRatio(of: tokens) > 2.4)
    }
}
