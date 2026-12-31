import XCTest
@preconcurrency import WhisperKit
@testable import TranslateLikeMe

final class DictationWhisperDecodingTests: XCTestCase {
    // Words are 0..<10, the end is 10, control tokens reach 20 and timestamps 20..<120.
    private let rules = DictationWhisperDecoding(special: SpecialTokens(
        endToken: 10, englishToken: 11, noSpeechToken: 12, noTimestampsToken: 13, specialTokenBegin: 10,
        startOfPreviousToken: 14, startOfTranscriptToken: 15, timeTokenBegin: 20, transcribeToken: 16,
        translateToken: 17, whitespaceToken: 0
    ))

    private func allowed(after tokens: [Int], favoring favorite: Int = 3) -> Set<Int> {
        var scores = [Float](repeating: 0, count: 120)
        scores[favorite] = 50
        rules.constrain(&scores, after: tokens)
        return Set(scores.indices.filter { scores[$0] > -.infinity })
    }

    func testControlTokensAreNeverDecoded() {
        for tokens in [[], [20], [20, 3], [20, 3, 30], [20, 3, 30, 30]] {
            XCTAssertTrue(allowed(after: tokens).isDisjoint(with: 11..<20), "\(tokens)")
        }
    }

    func testFirstSegmentStartsWithinASecond() {
        XCTAssertEqual(allowed(after: []), Set(0...10).union(20...70))
    }

    func testTimestampsComeInPairsAndNeverGoBack() {
        XCTAssertEqual(allowed(after: [20]), Set(0...10), "Text follows an opening timestamp")
        XCTAssertEqual(allowed(after: [20, 3]), Set(0...10).union(21..<120), "A segment has some length")
        XCTAssertEqual(allowed(after: [20, 3, 30], favoring: 10), Set([10]).union(30..<120),
                       "A closing timestamp ends the transcript or opens the next segment")
        XCTAssertEqual(allowed(after: [20, 3, 30, 30]), Set(0...10))
    }

    func testTimestampsWinWhenTogetherTheyOutweighEveryWord() {
        var scores = [Float](repeating: 0, count: 120)
        scores[3] = 2
        rules.constrain(&scores, after: [20, 3])
        XCTAssertEqual(scores[3], -.infinity)
        XCTAssertEqual(scores[40], 0)
    }

    func testNextWindowStartsAtTheSegmentLeftOpen() {
        let open = rules.window(of: [20, 3, 30, 30, 4])
        XCTAssertEqual(open.tokens, [20, 3, 30])
        XCTAssertEqual(open.advance, 10 * 320)
        let closed = rules.window(of: [20, 3, 30, 30, 4, 45])
        XCTAssertEqual(closed.tokens, [20, 3, 30, 30, 4, 45])
        XCTAssertEqual(closed.advance, 480_000)
        XCTAssertEqual(rules.window(of: [20, 3]).advance, 480_000)
        XCTAssertEqual(rules.window(of: [20, 20, 3]).advance, 480_000, "A window always moves forward")
    }

    func testRecitedGlossaryIsNotATerm() {
        let terms = ["Veedma", "Wiltodelta", "kubectl"]
        XCTAssertTrue(rules.isOneTerm("veedma.", of: terms))
        XCTAssertFalse(rules.isOneTerm("Veedma, Wiltodelta, kubectl", of: terms))
        XCTAssertFalse(rules.isOneTerm("Zavtrov 5", of: terms))
    }

    func testBestAttemptWinsOverTheLastOne() {
        func attempt(_ probability: Float, repetitive: Bool = false) -> DictationWhisperDecoding.Attempt {
            .init(tokens: [], logProbability: probability, noSpeech: 0, isRepetitive: repetitive)
        }
        XCTAssertFalse(attempt(-4.4).beats(attempt(-1.1)))
        XCTAssertTrue(attempt(-1.1).beats(attempt(-1.2)))
        XCTAssertTrue(attempt(-2).beats(attempt(-0.1, repetitive: true)), "A loop is confident and wrong")
    }
}
