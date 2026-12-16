// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveAdapters
import OpenSkydiveCore
import Testing

struct DemoAdapterTests {
    @Test func roundTripsTextThroughTheBoundAdapter() async throws {
        let adapter = DemoAdapter(delay: .zero)
        var session = AgentSession(binding: adapter.binding)
        let request = try session.requireSubmission("只看华东区")
        let reply = try await adapter.send(request)
        session.resolve(.success(reply), for: request)
        #expect(session.state == .completed("只看华东区"))
    }

    @Test(arguments: [
        SessionBinding(clientID: "demo", sessionID: "other"),
        SessionBinding(clientID: "other", sessionID: "local-01"),
    ])
    func rejectsMismatchedClientOrSession(_ foreignBinding: SessionBinding) async throws {
        let adapter = DemoAdapter(delay: .zero)
        var session = AgentSession(binding: foreignBinding)
        let request = try session.requireSubmission("hello")
        await #expect(throws: DemoAdapter.Failure.wrongSession) {
            try await adapter.send(request)
        }
    }

    @Test func cancelledTaskDoesNotEcho() async throws {
        let adapter = DemoAdapter()
        var session = AgentSession(binding: adapter.binding)
        let request = try session.requireSubmission("hello")
        let task = Task { try await adapter.send(request) }
        task.cancel()
        await #expect(throws: CancellationError.self) {
            try await task.value
        }
    }
}
