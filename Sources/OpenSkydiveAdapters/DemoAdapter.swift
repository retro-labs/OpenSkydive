// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveCore

/// An offline echo with a short delay to make replacement and stopping easy to try.
public struct DemoAdapter: AgentAdapter {
    public enum Failure: Error {
        case wrongSession
    }

    public let binding = SessionBinding(clientID: "demo", sessionID: "local-01")
    private let delay: Duration

    public init(delay: Duration = .seconds(3)) {
        self.delay = delay
    }

    public func send(_ request: AgentRequest) async throws -> String {
        guard request.binding == binding else { throw Failure.wrongSession }
        try await Task.sleep(for: delay)
        try Task.checkCancellation()
        return request.text
    }
}
