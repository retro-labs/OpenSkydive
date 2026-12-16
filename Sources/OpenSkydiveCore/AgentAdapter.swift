// SPDX-License-Identifier: GPL-3.0-only

import Foundation

/// Identifies one conversation within one client. A foreground window is not a session ID.
public struct SessionBinding: Equatable, Sendable {
    public let clientID: String
    public let sessionID: String

    public init(clientID: String, sessionID: String) {
        self.clientID = clientID
        self.sessionID = sessionID
    }
}

/// Each submission gets a new identity, including repeated prompts in the same conversation.
public struct AgentRequest: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let binding: SessionBinding
    public let text: String
    public let image: Data?
}

/// A transport bound to a single conversation for its lifetime.
public protocol AgentAdapter: Sendable {
    var binding: SessionBinding { get }

    /// Reject foreign bindings, honor task cancellation, and return the final text reply.
    func send(_ request: AgentRequest) async throws -> String
}
