import Accelerate
@preconcurrency import WhisperKit

// Whisper's decoding rules on plain scores and tokens, apart from the network.
struct DictationWhisperDecoding {
    struct Attempt {
        let tokens: [Int]
        let logProbability: Float
        let noSpeech: Float
        let isRepetitive: Bool

        var isImprobable: Bool { logProbability < -1 }
        var isSilence: Bool { isImprobable && noSpeech > 0.6 }

        func beats(_ other: Attempt) -> Bool {
            isRepetitive == other.isRepetitive ? logProbability > other.logProbability : !isRepetitive
        }
    }

    private static let samplesPerTimestamp = 320
    let special: SpecialTokens

    // The reference's timestamp grammar: timestamps come in pairs, never go back,
    // and win whenever together they outweigh every word.
    func constrain(_ scores: inout [Float], after tokens: [Int]) {
        let time = special.timeTokenBegin
        func forbid(_ range: Range<Int>) { for index in range { scores[index] = -.infinity } }
        forbid((special.endToken + 1)..<time)
        if tokens.isEmpty {
            // The first segment starts within a second.
            forbid((time + 51)..<scores.count)
        } else {
            let last = tokens[tokens.count - 1] >= time
            let beforeLast = tokens.count < 2 || tokens[tokens.count - 2] >= time
            if last { forbid(beforeLast ? time..<scores.count : 0..<special.endToken) }
            if let newest = tokens.last(where: { $0 >= time }) {
                forbid(time..<(last && !beforeLast ? newest : newest + 1))
            }
        }
        if Self.logSum(Array(scores[time...])) > vDSP.maximum(scores[..<time]) { forbid(0..<time) }
    }

    // Two timestamps in a row end one segment and open the next. When the last
    // one was left open, the next window starts from it and hears it whole.
    func window(of tokens: [Int]) -> (tokens: [Int], advance: Int) {
        let time = special.timeTokenBegin
        let boundary = tokens.indices.dropFirst().last { tokens[$0] >= time && tokens[$0 - 1] >= time }
        let endsClosed = tokens.count > 1 && tokens[tokens.count - 1] >= time && tokens[tokens.count - 2] < time
        guard let boundary, !endsClosed, tokens[boundary - 1] > time else {
            return (tokens, WhisperAudioFeatures.samples)
        }
        return (Array(tokens[..<boundary]), (tokens[boundary - 1] - time) * Self.samplesPerTimestamp)
    }

    func isOneTerm(_ text: String, of terms: [String]) -> Bool {
        terms.filter { text.localizedCaseInsensitiveContains($0) }.count == 1
    }

    static func logSum(_ scores: [Float]) -> Float {
        let top = vDSP.maximum(scores)
        guard top > -.infinity else { return top }
        return top + log(vDSP.sum(vForce.exp(vDSP.add(-top, scores))))
    }
}
