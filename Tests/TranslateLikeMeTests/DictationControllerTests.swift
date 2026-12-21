import Foundation
import XCTest
@testable import TranslateLikeMe

@MainActor
final class DictationControllerTests: XCTestCase {
    func testListeningAppearsOnlyOnceTheMicrophoneDeliversAudio() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        recorder.isListening = false
        let shown = expectation(description: "Listening shown after first audio")
        let controller = DictationController(enabled: true, engine: engine, recorder: recorder,
            interaction: DictationInteraction(endCapture: {}, showError: { _ in }, showResult: { _ in }, showCapture: {
                XCTAssertTrue(recorder.isListening, "No Listening before the microphone delivers audio")
                shown.fulfill()
            }), saveModel: { _ in })
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        XCTAssertEqual(recorder.starts, 1)
        XCTAssertEqual(controller.phase, .starting)
        recorder.isListening = true
        await fulfillment(of: [shown], timeout: 2)
        XCTAssertEqual(controller.phase, .recording)
        controller.cancel()
    }

    func testRecognitionWaitsForTheRecordingToFinishDraining() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        recorder.blockDrain = true
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        controller.shortcutReleased()
        await recorder.waitForDrain()
        XCTAssertEqual(controller.phase, .recognizing)
        XCTAssertTrue(engine.transcribed.isEmpty)
        recorder.finishDrain()
        await controller.operation?.value
        XCTAssertEqual(engine.transcribed, [recorder.audio])
        XCTAssertFalse(recorder.hasAudio)
    }

    func testCancellationWhileDrainingNeverRecognizesTheDiscardedAudio() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        recorder.blockDrain = true
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        controller.shortcutReleased()
        await recorder.waitForDrain()
        controller.cancel()
        XCTAssertFalse(recorder.hasAudio)
        recorder.finishDrain()
        await controller.operation?.value
        XCTAssertTrue(engine.transcribed.isEmpty)
        XCTAssertEqual(controller.phase, .ready)
    }

    func testTranscriptGoesToDeliveryAndOnlyAnUndeliveredOneIsShown() async {
        for delivered in [true, false] {
            let engine = ControlledDictationEngine()
            engine.transcript = "Привет, world!"
            let recorder = ControlledDictationRecorder()
            let results = LastResults()
            var deliveries: [String] = []
            var shown: [String] = []
            let controller = DictationController(enabled: true, engine: engine, recorder: recorder,
                interaction: DictationInteraction(endCapture: {}, showError: { _ in },
                                                  showResult: { shown.append($0) }, deliver: {
                    XCTAssertEqual(results[.dictation], $0.text, "Retain before attempting delivery")
                    deliveries.append($0.text)
                    XCTAssertTrue(TranslationActivity.shared.isBusy, "Capture owns activity through delivery")
                    return delivered
                }), results: results, saveModel: { _ in })
            controller.restore()
            await controller.operation?.value
            controller.shortcutPressed()
            controller.shortcutReleased()
            await controller.operation?.value
            XCTAssertEqual(deliveries, ["Привет, world!"])
            XCTAssertEqual(shown, delivered ? [] : ["Привет, world!"])
            XCTAssertEqual(results[.dictation], "Привет, world!")
            XCTAssertEqual(controller.phase, .ready)
            XCTAssertFalse(TranslationActivity.shared.isBusy)
        }
    }

    func testEvictedModelLoadsAfterReleaseWithoutLosingCapturedAudio() async throws {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        XCTAssertTrue(engine.loaded)
        engine.blockNextPreparation = true
        controller.releaseForMemoryPressure()
        await engine.waitForUnload()
        XCTAssertFalse(engine.loaded)

        controller.shortcutPressed()
        XCTAssertEqual(recorder.starts, 1, "Capture must start on press, before any model await")
        guard recorder.starts == 1 else {
            controller.cancel()
            await controller.operation?.value
            return
        }
        controller.shortcutReleased()
        XCTAssertEqual(recorder.stops, 1, "A short hold must retain its audio for recognition")
        await engine.waitForPreparation()
        XCTAssertEqual(controller.phase, .recognizing)
        XCTAssertTrue(recorder.hasAudio, "Keep the drained recording while the model loads")
        engine.finishPreparation()
        await controller.operation?.value
        XCTAssertEqual(engine.transcribed, [recorder.audio])
        XCTAssertFalse(recorder.hasAudio)
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertNil(controller.error)
    }

    func testCancelledInitialPreparationRestartsBeforeReportingReady() async {
        let engine = ControlledDictationEngine()
        engine.blockNextPreparation = true
        let controller = makeController(engine: engine, recorder: ControlledDictationRecorder())
        controller.restore()
        await engine.waitForPreparation()
        XCTAssertEqual(controller.phase, .preparing)
        let interrupted = controller.operation
        controller.cancel()
        XCTAssertEqual(controller.phase, .cancelling)
        engine.blockNextPreparation = true
        engine.finishPreparation()
        await interrupted?.value
        await engine.waitForPreparation()
        XCTAssertEqual(controller.phase, .preparing)
        XCTAssertFalse(engine.loaded)
        engine.finishPreparation()
        await controller.operation?.value
        XCTAssertEqual(engine.preparations, [true, true])
        XCTAssertTrue(engine.loaded)
        XCTAssertEqual(controller.phase, .ready)
    }

    func testCancellationWhileReloadingNeverRecognizesTheDiscardedRecording() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.releaseForMemoryPressure()
        await engine.waitForUnload()
        engine.blockNextPreparation = true
        controller.shortcutPressed()
        controller.shortcutReleased()
        await engine.waitForPreparation()
        controller.cancel()
        XCTAssertFalse(recorder.hasAudio)
        engine.finishPreparation()
        await controller.operation?.value
        XCTAssertTrue(engine.transcribed.isEmpty)
        XCTAssertEqual(recorder.starts, 1)
        XCTAssertEqual(controller.phase, .ready)
    }

    func testTerminationDoesNotRestartInterruptedPreparation() async {
        let engine = ControlledDictationEngine()
        engine.blockNextPreparation = true
        let controller = makeController(engine: engine, recorder: ControlledDictationRecorder())
        controller.restore()
        await engine.waitForPreparation()
        controller.cancel()
        controller.shutdown()
        engine.finishPreparation()
        await controller.operation?.value
        XCTAssertEqual(engine.preparations, [true])
        XCTAssertFalse(engine.loaded)
    }

    func testFailedRestartOffersRetryInsteadOfReportingReady() async {
        let engine = ControlledDictationEngine()
        engine.blockNextPreparation = true
        let controller = makeController(engine: engine, recorder: ControlledDictationRecorder())
        controller.restore()
        await engine.waitForPreparation()
        let interrupted = controller.operation
        controller.cancel()
        engine.failNextPreparation = true
        engine.finishPreparation()
        await interrupted?.value
        await controller.operation?.value
        XCTAssertEqual(engine.preparations, [true, true])
        XCTAssertFalse(engine.loaded)
        XCTAssertEqual(controller.phase, .failed)
        XCTAssertTrue(controller.error?.contains("Try Again") == true)
    }

    func testModelChangeDuringDownloadCancelsAndRestartsWithTheNewChoice() async {
        let engine = ControlledDictationEngine()
        engine.blockNextPreparation = true
        let controller = makeController(engine: engine, recorder: ControlledDictationRecorder())
        controller.restore()
        await engine.waitForPreparation()
        let previous = controller.operation
        controller.selectModel(.qwen3ASR)
        XCTAssertEqual(controller.phase, .cancelling)
        engine.finishPreparation()
        await previous?.value
        await controller.operation?.value
        XCTAssertEqual(engine.models, [.turbo, .qwen3ASR])
        XCTAssertEqual(engine.loadedModel, .qwen3ASR)
        XCTAssertEqual(controller.phase, .ready)
    }

    func testModelChoicePersistsWhileDisabledWithoutPreparingOrRequestingTheMicrophone() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        var saved: [DictationModel] = []
        let controller = DictationController(enabled: false, model: .qwen3ASR, engine: engine, recorder: recorder,
            interaction: DictationInteraction(endCapture: {},
                                              showError: { _ in }, showResult: { _ in }),
            saveModel: { saved.append($0) })
        XCTAssertEqual(controller.model, .qwen3ASR)
        for model in DictationModel.allCases {
            controller.selectModel(model)
            controller.selectModel(model)
            XCTAssertEqual(controller.model, model)
        }
        XCTAssertEqual(saved, DictationModel.allCases)
        XCTAssertNil(controller.operation)
        XCTAssertTrue(engine.models.isEmpty)
        XCTAssertEqual(recorder.permissions, 0)
    }

    func testRecordingRejectsModelChanges() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        XCTAssertEqual(recorder.starts, 1)
        for model in DictationModel.allCases {
            controller.selectModel(model)
            XCTAssertEqual(controller.model, .turbo)
        }
        XCTAssertEqual(engine.models, [.turbo])
        controller.cancel()
    }

    func testMicrophoneStartupFailureReportsTheCauseAndReleasesCapture() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        recorder.startError = .microphone
        controller.shortcutPressed()
        XCTAssertEqual(recorder.starts, 1)
        XCTAssertEqual(controller.phase, .failed)
        XCTAssertEqual(controller.error, DictationError.microphone.localizedDescription)
        XCTAssertFalse(recorder.hasAudio)
        XCTAssertFalse(TranslationActivity.shared.isBusy)
        XCTAssertTrue(engine.transcribed.isEmpty)
    }

    func testInterruptedAudioNeverRecognizesPartialRecording() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        XCTAssertTrue(recorder.hasAudio)
        recorder.onEnd?(false)
        XCTAssertEqual(controller.phase, .failed)
        XCTAssertFalse(recorder.hasAudio)
        XCTAssertFalse(TranslationActivity.shared.isBusy)
        XCTAssertTrue(engine.transcribed.isEmpty)
    }

    private func makeController(engine: ControlledDictationEngine,
                                recorder: ControlledDictationRecorder,
                                activityVisibility: @escaping (Bool) -> Void = { _ in }) -> DictationController {
        DictationController(enabled: true, engine: engine, recorder: recorder,
                            interaction: DictationInteraction(endCapture: { activityVisibility(false) },
                                                              showError: { _ in }, showResult: { _ in },
                                                              showCapture: { activityVisibility(true) }),
                            saveModel: { _ in })
    }
}

// Input preparation between holds (raw prepared capture).
extension DictationControllerTests {
    func testHeldShortcutStartsRecordingAfterModelPreparation() async {
        let engine = ControlledDictationEngine()
        let recorder = ControlledDictationRecorder()
        recorder.isListening = false
        var activityShown = false
        let controller = makeController(engine: engine, recorder: recorder) { activityShown = $0 }
        controller.restore()
        await controller.operation?.value
        XCTAssertEqual(engine.loadedModel, .turbo)
        engine.blockNextPreparation = true
        controller.selectModel(.qwen3ASR)
        guard await engine.waitForPreparation(timeout: .seconds(2)) else {
            return XCTFail("The selected model did not begin preparing")
        }
        XCTAssertEqual(controller.model, .qwen3ASR)
        XCTAssertEqual(controller.phase, .preparing)
        controller.shortcutPressed()
        XCTAssertTrue(activityShown)
        XCTAssertEqual(recorder.starts, 0)
        engine.finishPreparation()
        await controller.operation?.value
        XCTAssertTrue(activityShown)
        XCTAssertEqual(recorder.starts, 1)
        XCTAssertEqual(engine.loadedModel, .qwen3ASR)
        XCTAssertEqual(engine.models, [.turbo, .qwen3ASR])
        XCTAssertEqual(controller.phase, .starting)
        controller.shortcutCancelled()
        XCTAssertFalse(activityShown)
    }

    func testReleasedOrCancelledShortcutDoesNotStartRecordingAfterPreparation() async {
        for release in [true, false] {
            let engine = ControlledDictationEngine()
            engine.blockNextPreparation = true
            let recorder = ControlledDictationRecorder()
            var activityShown = false
            let controller = makeController(engine: engine, recorder: recorder) { activityShown = $0 }
            controller.restore()
            guard await engine.waitForPreparation(timeout: .seconds(2)) else {
                return XCTFail("The model did not begin preparing")
            }
            controller.shortcutPressed()
            XCTAssertTrue(activityShown)
            if release { controller.shortcutReleased() } else { controller.shortcutCancelled() }
            XCTAssertFalse(activityShown)
            engine.finishPreparation()
            await controller.operation?.value
            XCTAssertEqual(controller.phase, .ready)
            XCTAssertEqual(recorder.starts, 0)
            XCTAssertFalse(TranslationActivity.shared.isBusy)
        }
    }

    func testInputIsPreparedOnlyAfterMicrophoneAccessIsGranted() async {
        let engine = ControlledDictationEngine()
        let denied = ControlledDictationRecorder()
        denied.permitted = false
        let refused = makeController(engine: engine, recorder: denied)
        refused.restore()
        await refused.operation?.value
        XCTAssertEqual(denied.permissions, 1)
        XCTAssertTrue(denied.warmUps.isEmpty)

        let recorder = ControlledDictationRecorder()
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        XCTAssertEqual(recorder.warmUps, [false])
        controller.systemDidWake()
        XCTAssertEqual(recorder.warmUps, [false, true])
    }

    func testRecognitionLimitShowsTheShorterRecordingGuidance() async {
        let engine = ControlledDictationEngine()
        engine.recognitionError = .recognitionLimit
        let controller = makeController(engine: engine, recorder: ControlledDictationRecorder())
        controller.restore()
        await controller.operation?.value
        controller.shortcutPressed()
        controller.shortcutReleased()
        await controller.operation?.value
        XCTAssertEqual(controller.error, DictationError.recognitionLimit.localizedDescription)
    }

    func testWakeDoesNotPrepareInputWhileDisabled() {
        let recorder = ControlledDictationRecorder()
        let controller = DictationController(enabled: false, engine: ControlledDictationEngine(), recorder: recorder,
            interaction: DictationInteraction(endCapture: {},
                                              showError: { _ in }, showResult: { _ in }),
            saveModel: { _ in })
        controller.systemDidWake()
        XCTAssertTrue(recorder.warmUps.isEmpty)
    }

    func testEvictedModelBeginsReloadingDuringSpeechAndUnwindsOnCancel() async {
        let engine = ControlledDictationEngine()
        engine.transcript = "Ready before release."
        let recorder = ControlledDictationRecorder()
        recorder.isListening = false
        let controller = makeController(engine: engine, recorder: recorder)
        controller.restore()
        await controller.operation?.value
        controller.releaseForMemoryPressure()
        await engine.waitForUnload()
        XCTAssertFalse(engine.loaded)

        engine.blockNextPreparation = true
        controller.shortcutPressed()
        XCTAssertEqual(controller.phase, .starting)
        XCTAssertEqual(engine.preparations, [true], "Wait for real microphone signal before reloading")
        recorder.isListening = true
        let startedReload = await engine.waitForPreparation(timeout: .milliseconds(600))
        XCTAssertTrue(startedReload, "Evicted model must start reloading during speech")
        guard startedReload else {
            controller.cancel()
            return
        }
        XCTAssertEqual(controller.phase, .recording, "Reload runs in parallel while the user is still speaking")
        XCTAssertEqual(engine.preparations, [true, false])
        engine.finishPreparation()
        controller.shortcutReleased()
        await controller.operation?.value
        XCTAssertEqual(engine.preparations, [true, false], "Already-warmed model skips a duplicate post-release reload")
        XCTAssertEqual(engine.transcribed, [recorder.audio])

        controller.releaseForMemoryPressure()
        await engine.waitForUnload()
        engine.blockNextPreparation = true
        controller.shortcutPressed()
        let startedSecond = await engine.waitForPreparation(timeout: .milliseconds(600))
        XCTAssertTrue(startedSecond)
        guard startedSecond else {
            controller.cancel()
            return
        }
        XCTAssertEqual(controller.phase, .recording)
        controller.setEnabled(false)
        XCTAssertEqual(controller.phase, .disabled)
        engine.finishPreparation()
        await engine.waitForUnload()
        XCTAssertFalse(engine.loaded)
        XCTAssertEqual(engine.transcribed.count, 1)
    }
}
