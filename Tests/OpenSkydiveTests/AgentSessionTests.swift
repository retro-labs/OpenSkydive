// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveCore
import Testing

struct AgentSessionTests {
    private let binding = SessionBinding(clientID: "test", sessionID: "A")

    @Test func blankInputDoesNotReplaceRunningRequest() throws {
        var session = AgentSession(binding: binding)
        let request = try session.requireSubmission("  inspect the table\n")
        #expect(request.text == "inspect the table")
        #expect(request.binding == binding)
        let blank = session.submit("\n \t ")
        #expect(blank == nil)
        #expect(session.activeRequest == request)
    }

    @Test func replacingAPromptDiscardsLateSuccessAndFailure() throws {
        var session = AgentSession(binding: binding)
        let first = try session.requireSubmission("all regions")
        let second = try session.requireSubmission("east only")

        session.resolve(.success("all"), for: first)
        session.resolve(.failure(CancellationError()), for: first)
        #expect(session.activeRequest == second)
        session.resolve(.success("east"), for: second)
        #expect(session.state == .completed("east"))
    }

    @Test func stopInvalidatesRepliesEvenAfterRepeatingTheSamePrompt() throws {
        var session = AgentSession(binding: binding)
        let old = try session.requireSubmission("sort")
        session.stop()
        session.resolve(.success("late"), for: old)
        #expect(session.state == .stopped)

        let current = try session.requireSubmission("sort")
        session.resolve(.failure(CancellationError()), for: old)
        session.resolve(.success("still late"), for: old)
        #expect(session.activeRequest == current)
        session.resolve(.success("fresh"), for: current)
        #expect(session.state == .completed("fresh"))
    }

    @Test func replyFromAnotherSessionIsIgnored() throws {
        var first = AgentSession(binding: binding)
        var second = AgentSession(binding: .init(clientID: "test", sessionID: "B"))
        let foreign = try first.requireSubmission("hello")
        let local = try second.requireSubmission("hello")
        second.resolve(.success("from A"), for: foreign)
        #expect(second.activeRequest == local)
    }

    @Test func terminalResultIsAcceptedOnlyOnceAndCanBeRetried() throws {
        var session = AgentSession(binding: binding)
        let request = try session.requireSubmission("hello")
        session.resolve(.failure(CancellationError()), for: request)
        session.resolve(.success("duplicate"), for: request)
        session.stop()
        #expect(session.state == .failed)

        let retry = try session.requireSubmission("hello")
        session.resolve(.success("ok"), for: retry)
        #expect(session.state == .completed("ok"))
    }
}

extension AgentSession {
    mutating func requireSubmission(
        _ prompt: String, at location: SourceLocation = #_sourceLocation
    ) throws -> AgentRequest {
        let request = submit(prompt)
        return try #require(request, sourceLocation: location)
    }
}
