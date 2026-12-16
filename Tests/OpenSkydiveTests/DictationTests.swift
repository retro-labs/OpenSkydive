// SPDX-License-Identifier: GPL-3.0-only

import Testing

@testable import OpenSkydive

@Test @MainActor func missingMicrophoneAllowsRetryAndTextSubmission() async throws {
    var checks = 0
    let voice = Dictation {
        checks += 1
        return false
    }
    let model = Workspace(voice: voice)
    defer { model.stop() }
    model.prompt = "保留这段草稿"
    for attempt in 1...2 {
        model.toggleVoice()
        for _ in 0..<100 where checks < attempt { await Task.yield() }
        try #require(checks == attempt)
        #expect(model.status.contains("麦克风"))
        #expect(!model.voice.listening)
        #expect(model.prompt == "保留这段草稿")
    }
    model.submit()
    #expect(model.session.activeRequest?.text == "保留这段草稿")
}
