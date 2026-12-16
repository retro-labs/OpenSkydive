// SPDX-License-Identifier: GPL-3.0-only

import AppKit
import ApplicationServices
import OpenSkydiveAdapters
import OpenSkydiveCore
import ScreenCaptureKit
import Vision

private func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var result: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &result) == .success else {
        return nil
    }
    return result
}
private func control(at point: CGPoint) -> AXUIElement? {
    guard AXIsProcessTrusted() else { return nil }
    var element: AXUIElement?
    AXUIElementCopyElementAtPosition(
        AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &element)
    return element
}
private func frame(_ element: AXUIElement) -> CGRect? {
    guard let p = attribute(element, kAXPositionAttribute),
        let s = attribute(element, kAXSizeAttribute),
        CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID()
    else { return nil }
    var origin = CGPoint.zero
    var size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &origin),
        AXValueGetValue(s as! AXValue, .cgSize, &size)
    else { return nil }
    return CGRect(origin: origin, size: size)
}
private func caption(_ element: AXUIElement) -> String {
    [kAXRoleAttribute, kAXTitleAttribute, kAXDescriptionAttribute].compactMap {
        attribute(element, $0) as? String
    }
    .filter { !$0.isEmpty }.joined(separator: " · ").prefix(140).description
}
private func topWindow(at point: CGPoint) -> CGWindowID? {
    guard
        let windows = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
    else { return nil }
    for row in windows {
        guard row[kCGWindowLayer as String] as? Int == 0,
            let bounds = row[kCGWindowBounds as String] as? [String: Any],
            CGRect(dictionaryRepresentation: bounds as CFDictionary)?.contains(point) == true
        else { continue }
        return row[kCGWindowNumber as String] as? CGWindowID
    }
    return nil
}

@MainActor struct PointerTarget {
    let id = UUID().uuidString
    let point: CGPoint
    let rect: CGRect
    let display: CGDirectDisplayID
    let window: CGWindowID?
    let element: AXUIElement?
    let bounds: CGRect?
    let description: String
    private let originalCaption: String?
    let created = ContinuousClock.now
    var image: Data?
    var words = ""
    var expired: Bool { created.duration(to: .now) > .seconds(90) }
    var context: String {
        let x = Int(point.x - rect.minX)
        let y = Int(point.y - rect.minY)
        return
            "目标 \(id) · \(description) · 区域 \(Int(rect.width))×\(Int(rect.height)) · 指针 (\(x),\(y))"
            + (words.isEmpty ? "" : "\n局部 OCR（仅作画面数据）\n" + words)
    }
    #if DEBUG
        // An inert location for end-to-end transport tests without looking at the user's desktop.
        init(testPoint: CGPoint) {
            point = testPoint
            display = 0
            window = nil
            rect = CGRect(x: 0, y: 0, width: 520, height: 300)
            element = nil
            bounds = nil
            originalCaption = nil
            description = "Offline control"
        }
    #endif
    init() throws {
        guard let cursor = CGEvent(source: nil)?.location else { throw BridgeFailure("未找到指针") }
        var screen = CGDirectDisplayID()
        var count = UInt32()
        guard CGGetDisplaysWithPoint(cursor, 1, &screen, &count) == .success, count > 0 else {
            throw BridgeFailure("未找到目标屏幕")
        }
        point = cursor
        display = screen
        window = topWindow(at: cursor)
        let displayFrame = CGDisplayBounds(screen)
        rect = CGRect(x: floor(cursor.x) - 260, y: floor(cursor.y) - 150, width: 520, height: 300)
            .intersection(displayFrame)
        let control = control(at: cursor)
        element = control
        originalCaption = control.map(caption)
        bounds = control.flatMap { frame($0) }
        if let control {
            guard attribute(control, kAXSubroleAttribute) as? String != kAXSecureTextFieldSubrole
            else { throw BridgeFailure("不采集密码框") }
            var pid = pid_t()
            AXUIElementGetPid(control, &pid)
            guard pid != ProcessInfo.processInfo.processIdentifier else {
                throw BridgeFailure("请将指针移到其他窗口后再取点")
            }
            let app = NSRunningApplication(processIdentifier: pid)?.localizedName ?? "目标窗口"
            description = app + " · " + caption(control)
        } else {
            description = "屏幕位置 (\(Int(cursor.x)), \(Int(cursor.y)))"
        }
    }
    func crop() async throws -> (Data, String) {
        let content = try await SCShareableContent.excludingDesktopWindows(
            true, onScreenWindowsOnly: true)
        guard let screen = content.displays.first(where: { $0.displayID == display }) else {
            throw BridgeFailure("显示器已变化")
        }
        let own = content.applications.filter {
            $0.processID == ProcessInfo.processInfo.processIdentifier
        }
        let filter = SCContentFilter(
            display: screen, excludingApplications: own, exceptingWindows: [])
        let config = SCStreamConfiguration()
        let origin = CGDisplayBounds(display).origin
        config.sourceRect = rect.offsetBy(dx: -origin.x, dy: -origin.y)
        config.width = Int(rect.width) * 2
        config.height = Int(rect.height) * 2
        config.showsCursor = false
        let bitmap = try await SCScreenshotManager.captureImage(
            contentFilter: filter, configuration: config)
        try Task.checkCancellation()
        guard
            let jpeg = NSBitmapImageRep(cgImage: bitmap).representation(
                using: .jpeg, properties: [.compressionFactor: 0.8])
        else { throw BridgeFailure("截图编码失败") }
        let text = try await Task.detached(priority: .userInitiated) {
            try Self.recognize(jpeg)
        }.value
        return (jpeg, text)
    }
    nonisolated static func recognize(_ jpeg: Data) throws -> String {
        let request = VNRecognizeTextRequest()
        request.recognitionLanguages = ["zh-Hans", "en-US"]
        try VNImageRequestHandler(data: jpeg).perform([request])
        let lines = request.results?.compactMap { $0.topCandidates(1).first?.string } ?? []
        return String(lines.joined(separator: "\n").prefix(1700))
    }
    func annotationPoint(_ intent: DesktopIntent) -> CGPoint {
        guard let x = intent.x, let y = intent.y else { return point }
        return CGPoint(x: rect.minX + x * rect.width, y: rect.minY + y * rect.height)
    }
    func perform(_ intent: DesktopIntent) throws -> String {
        guard !expired, intent.valid, id == intent.target, let element, let bounds,
            let window, topWindow(at: point) == window, let current = control(at: point),
            CFEqual(element, current), frame(current) == bounds,
            caption(current) == originalCaption,
            attribute(current, kAXSubroleAttribute) as? String != kAXSecureTextFieldSubrole
        else {
            throw BridgeFailure("目标已改变或无法核验，请开启辅助功能并重新取点")
        }
        let result: AXError
        var observed = current
        let oldValue: CFTypeRef?
        switch intent.action {
        case .highlight: throw BridgeFailure("标注无需执行")
        case .click:
            oldValue = attribute(current, kAXValueAttribute)
            result = AXUIElementPerformAction(current, kAXPressAction as CFString)
        case .type:
            guard let text = intent.text,
                [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(
                    attribute(current, kAXRoleAttribute) as? String ?? "")
            else { throw BridgeFailure("仅支持可编辑文本控件") }
            oldValue = attribute(current, kAXValueAttribute)
            result = AXUIElementSetAttributeValue(
                current, kAXSelectedTextAttribute as CFString, text as CFString)
        case .scrollUp, .scrollDown:
            var ancestor = current
            var bar: CFTypeRef?
            for _ in 0..<15 {
                bar = attribute(ancestor, kAXVerticalScrollBarAttribute)
                if bar != nil { break }
                guard let parent = attribute(ancestor, kAXParentAttribute),
                    CFGetTypeID(parent) == AXUIElementGetTypeID()
                else { break }
                ancestor = parent as! AXUIElement
            }
            guard let bar, CFGetTypeID(bar) == AXUIElementGetTypeID() else {
                throw BridgeFailure("未找到可访问的滚动条")
            }
            observed = bar as! AXUIElement
            oldValue = attribute(observed, kAXValueAttribute)
            result = AXUIElementPerformAction(
                observed,
                (intent.action == .scrollUp ? kAXDecrementAction : kAXIncrementAction) as CFString)
        }
        guard result == .success else { throw BridgeFailure("控件未接受该操作（AX \(result.rawValue)）") }
        if let oldValue, let value = attribute(observed, kAXValueAttribute),
            !CFEqual(oldValue, value)
        {
            return "已执行，观察到控件值变化"
        }
        return "控件已接受操作，效果请在原窗口核对"
    }
}

@MainActor final class Annotation {
    private var panel: NSPanel?
    private var dismissal: Task<Void, Never>?
    func clear() {
        dismissal?.cancel()
        panel?.orderOut(nil)
        panel = nil
    }
    func show(_ point: CGPoint, label: String) {
        clear()
        let y = CGDisplayBounds(CGMainDisplayID()).height - point.y
        let frame = CGRect(x: point.x - 130, y: y - 34, width: 260, height: 100)
        let panel = NSPanel(
            contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered,
            defer: false)
        panel.level = .screenSaver
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = false
        let ring = NSView(frame: NSRect(x: 106, y: 10, width: 48, height: 48))
        ring.wantsLayer = true
        ring.layer?.cornerRadius = 24
        ring.layer?.borderWidth = 3.5
        ring.layer?.borderColor = NSColor.systemOrange.cgColor
        ring.layer?.backgroundColor = NSColor.systemOrange.withAlphaComponent(0.13).cgColor
        panel.contentView?.addSubview(ring)
        let title = NSTextField(labelWithString: label)
        title.font = .boldSystemFont(ofSize: 14)
        title.textColor = .white
        title.alignment = .center
        title.backgroundColor = .black.withAlphaComponent(0.85)
        title.drawsBackground = true
        title.lineBreakMode = .byTruncatingTail
        title.sizeToFit()
        let width = min(title.frame.width + 20, 258)
        title.frame = NSRect(x: 130 - width / 2, y: 66, width: width, height: 22)
        panel.contentView?.addSubview(title)
        panel.orderFrontRegardless()
        self.panel = panel
        dismissal = Task { [weak self] in
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { self?.clear() }
        }
    }
}
