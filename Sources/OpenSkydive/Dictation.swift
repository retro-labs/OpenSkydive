// SPDX-License-Identifier: GPL-3.0-only

import AVFoundation
import CoreAudio
import OpenSkydiveAudio
@preconcurrency import Speech

@MainActor @Observable final class Dictation {
    private let hasMicrophone: () -> Bool
    private var audio: AVAudioEngine?
    private var recognition: SFSpeechRecognitionTask?
    private var recognizer: SFSpeechRecognizer?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var key: UUID?
    var listening: Bool { key != nil }

    init(
        hasMicrophone: @escaping () -> Bool = {
            if #available(macOS 15, *) {
                return (try? AudioHardwareSystem.shared.defaultInputDevice) != nil
            }
            return AVCaptureDevice.default(for: .audio)?.isConnected == true
        }
    ) {
        self.hasMicrophone = hasMicrophone
    }

    func stop() {
        guard key != nil else { return }
        key = nil
        if let audio {
            audio.inputNode.removeTap(onBus: 0)
            audio.stop()
            self.audio = nil
        }
        request?.endAudio()
        recognition?.cancel()
        recognition = nil
        recognizer = nil
        request = nil
    }
    // Callbacks originate on audio and recognition queues, not on the main actor.
    private nonisolated static func tap(_ request: SFSpeechAudioBufferRecognitionRequest)
        -> AVAudioNodeTapBlock
    {
        { buffer, _ in request.append(buffer) }
    }
    private nonisolated static func resultHandler(
        _ callback: @escaping @MainActor @Sendable (String?, Bool, String?) -> Void
    ) -> @Sendable (SFSpeechRecognitionResult?, (any Error)?) -> Void {
        { result, error in
            let text = result?.bestTranscription.formattedString
            let final = result?.isFinal ?? false
            let message = error?.localizedDescription
            Task { @MainActor in callback(text, final, message) }
        }
    }
    private nonisolated static func authorization() async -> SFSpeechRecognizerAuthorizationStatus {
        await withCheckedContinuation { resume in
            SFSpeechRecognizer.requestAuthorization { resume.resume(returning: $0) }
        }
    }
    func start(
        locale: String, onText: @escaping @MainActor (String) -> Void,
        onError: @escaping @MainActor (String) -> Void
    ) async {
        guard key == nil else { return }
        let unavailable = "未检测到可用麦克风，请连接后重试，或直接输入文字"
        guard hasMicrophone() else {
            onError(unavailable)
            return
        }
        guard Bundle.main.object(forInfoDictionaryKey: "NSMicrophoneUsageDescription") != nil else {
            onError("请通过 make run 启动应用包后再使用听写")
            return
        }
        let session = UUID()
        key = session
        let auth = await Self.authorization()
        guard session == key else { return }
        guard auth == .authorized, await AVCaptureDevice.requestAccess(for: .audio) else {
            if session == key {
                stop()
                onError("需要在系统设置中允许麦克风和语音识别")
            }
            return
        }
        guard session == key else { return }
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: locale)),
            recognizer.isAvailable, recognizer.supportsOnDeviceRecognition
        else {
            stop()
            onError("此语言的本机听写不可用，请在系统设置中启用听写或切换语言")
            return
        }
        // Permissions and device changes can take place while awaiting authorization.
        guard hasMicrophone() else {
            stop()
            onError(unavailable)
            return
        }
        let engine = AVAudioEngine()
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        request.requiresOnDeviceRecognition = true
        do {
            try OSDMicrophone.start(engine, tap: Self.tap(request))
        } catch {
            stop()
            onError("听写启动失败，\(error.localizedDescription)")
            return
        }
        audio = engine
        self.request = request
        self.recognizer = recognizer
        recognition = recognizer.recognitionTask(
            with: request,
            resultHandler: Self.resultHandler { [weak self] text, final, message in
                guard let self, self.key == session else { return }
                if let text { onText(text) }
                if final || message != nil { self.stop() }
                if let message { onError(message) }
            })
    }
}
