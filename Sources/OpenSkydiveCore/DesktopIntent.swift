// SPDX-License-Identifier: GPL-3.0-only

import Foundation

public enum DesktopAction: String, Codable, Sendable, CaseIterable {
    case highlight, click, type, scrollUp, scrollDown
}

/// Normalized positions can only move annotations. Input stays bound to the sampled control.
public struct DesktopIntent: Codable, Sendable, Equatable {
    public let target: String
    public let action: DesktopAction
    public let x: Double?
    public let y: Double?
    public let label: String?
    public let text: String?

    public init(
        target: String, action: DesktopAction, x: Double? = nil, y: Double? = nil,
        label: String? = nil, text: String? = nil
    ) {
        self.target = target
        self.action = action
        self.x = x
        self.y = y
        self.label = label
        self.text = text
    }

    public var valid: Bool {
        guard !target.isEmpty, (label?.count ?? 0) <= 60 else { return false }
        if action == .type {
            guard let text, !text.isEmpty, text.count <= 500 else { return false }
        }
        if x != nil || y != nil {
            guard action == .highlight, let x, let y, (0...1).contains(x), (0...1).contains(y)
            else { return false }
        }
        return true
    }
}

/// One visible target and at most one pending action. Stopping revokes both.
public struct DesktopGate: Sendable {
    public private(set) var target: String?
    public private(set) var pending: DesktopIntent?
    public private(set) var allowsInput = false
    private var channel: String?
    public private(set) var sharing = false
    public init() {}

    public mutating func bind(_ id: String) {
        stop()
        target = id
    }
    public mutating func stop() { self = Self() }
    public mutating func enableInput(_ yes: Bool) {
        allowsInput = yes && target != nil
        pending = nil
    }
    public mutating func share(_ yes: Bool) {
        sharing = yes && target != nil
        channel = nil
        pending = nil
    }
    public mutating func claim(_ id: String) -> Bool {
        guard sharing, !id.isEmpty, channel == nil || channel == id else { return false }
        channel = id
        return true
    }
    public func authorized(_ id: String) -> Bool { sharing && channel == id }
    public mutating func reject() { pending = nil }
    public mutating func propose(_ intent: DesktopIntent) -> Bool {
        guard intent.valid, intent.target == target else { return false }
        if intent.action == .highlight { return true }
        guard allowsInput, pending == nil else { return false }
        pending = intent
        return true
    }
    public mutating func consume(_ intent: DesktopIntent) -> Bool {
        guard allowsInput, pending == intent, target == intent.target else { return false }
        stop()
        return true
    }
}
