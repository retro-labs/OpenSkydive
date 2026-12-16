// SPDX-License-Identifier: GPL-3.0-only

import Foundation

/// Single-flight session state. The caller owns the async task for the active request.
public struct AgentSession: Sendable {
    public enum State: Equatable, Sendable {
        case idle
        case running(AgentRequest)
        case completed(String)
        case stopped
        case failed
    }

    public let binding: SessionBinding
    public private(set) var state: State = .idle

    public init(binding: SessionBinding) {
        self.binding = binding
    }

    public var activeRequest: AgentRequest? {
        guard case .running(let request) = state else { return nil }
        return request
    }

    /// Replaces the current local request. Blank input leaves it untouched.
    @discardableResult
    public mutating func submit(_ text: String, image: Data? = nil) -> AgentRequest? {
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty else { return nil }
        let request = AgentRequest(binding: binding, text: prompt, image: image)
        state = .running(request)
        return request
    }

    /// Immediately invalidates local replies. This does not acknowledge any remote cancellation.
    public mutating func stop() {
        guard activeRequest != nil else { return }
        state = .stopped
    }

    public mutating func resolve(_ result: Result<String, any Error>, for request: AgentRequest) {
        // A transport may still complete after its task has been cancelled or superseded.
        guard activeRequest?.id == request.id else { return }
        switch result {
        case .success(let reply): state = .completed(reply)
        case .failure: state = .failed
        }
    }
}
