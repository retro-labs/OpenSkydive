// SPDX-License-Identifier: GPL-3.0-only

import Foundation
import OpenSkydiveAdapters
import Testing

@testable import OpenSkydive

// Enabled only by Tests/Integration/dsh-live.mjs with an isolated host and synthetic provider.
@Test(
    .enabled(if: ProcessInfo.processInfo.environment["OPENSKYDIVE_SWIFT_FIXTURE"] == "1"),
    .timeLimit(.minutes(1)))
@MainActor func isolatedDesktopSession() async throws {
    let model = Workspace()
    defer { model.bridge.reset() }
    let list = try await model.bridge.call("sessions")
    let sessions = try #require(list.sessions)
    try #require(sessions.count == 2)
    let a = sessions[0]
    try await model.connect(.live, fields: ["sessionId": a.sessionId, "host": a.host])
    #expect(model.session.binding.sessionID == a.sessionId)
    model.prompt = "native-roundtrip"
    model.submit()
    for _ in 0..<100 where model.running { try await Task.sleep(for: .milliseconds(60)) }
    #expect(model.session.state == .completed("offline reply"), "\(model.errorText)")
    model.prompt = "native-stop"
    model.submit()
    try await Task.sleep(for: .milliseconds(360))
    model.stop()
    for _ in 0..<100 where model.busy { try await Task.sleep(for: .milliseconds(60)) }
    #expect(model.status.contains("接受取消"), "\(model.status)")
    #expect(model.session.state == .stopped)
}

@Test @MainActor func stopCancelsDelayedPickAndVoiceStartup() async throws {
    let model = Workspace()
    model.schedulePick(after: .milliseconds(25))
    model.toggleVoice()
    model.stop()
    try await Task.sleep(for: .milliseconds(70))
    #expect(model.target == nil)
    #expect(!model.voice.listening)
    #expect(model.status.contains("已停止"))
}

#if DEBUG
    @Test(
        .enabled(if: ProcessInfo.processInfo.environment["OPENSKYDIVE_SWIFT_FIXTURE"] == "1"),
        .timeLimit(.minutes(1)))
    @MainActor func isolatedDesktopMCP() async throws {
        let model = Workspace()
        defer { model.bridge.reset() }
        let point = PointerTarget(testPoint: .init(x: 250, y: 180))
        model.target = point
        model.gate.bind(point.id)
        _ = try await model.bridge.call("desktop")
        let proc = Process()
        let input = Pipe()
        let output = Pipe()
        proc.executableURL = URL(fileURLWithPath: try #require(Bridge.node))
        proc.arguments = [Bridge.directory.appendingPathComponent("mcp.mjs").path]
        proc.standardInput = input
        proc.standardOutput = output
        try proc.run()
        defer {
            try? input.fileHandleForWriting.close()
            if proc.isRunning { proc.terminate() }
        }
        var lines = pipeLines(output.fileHandleForReading).makeAsyncIterator()
        func send(_ string: String) throws {
            try input.fileHandleForWriting.write(contentsOf: Data((string + "\n").utf8))
        }
        try send(
            #"{"id":1,"jsonrpc":"2.0","method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#
        )
        _ = try await lines.next()
        try send(#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        let context =
            #"{"id":2,"jsonrpc":"2.0","method":"tools/call","params":{"name":"openskydive_context"}}"#
        try send(context)
        let blocked = try await lines.next()
        #expect(blocked?.contains("isError") == true)
        model.gate.share(true)
        try send(context)
        let shared = try await lines.next()
        #expect(shared?.contains(point.id) == true)
        let propose =
            #"{"id":3,"jsonrpc":"2.0","method":"tools/call","params":{"name":"openskydive_propose","arguments":{"target":"\#(point.id)","action":"click"}}}"#
        try send(propose)
        let guided = try await lines.next()
        #expect(guided?.contains("isError") == true && model.gate.pending == nil)
        model.gate.enableInput(true)
        try send(propose)
        let review = try await lines.next()
        #expect(review?.contains("尚未执行") == true && model.gate.pending?.action == .click)
        model.stop()
        try send(propose)
        let stale = try await lines.next()
        #expect(stale?.contains("isError") == true && model.gate.pending == nil)
    }
#endif
