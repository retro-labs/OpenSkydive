// SPDX-License-Identifier: GPL-3.0-only

import AppKit
import OpenSkydiveAdapters
import OpenSkydiveCore

enum Client: String, CaseIterable {
    case demo, live, dsh, trae, qoder, workbuddy
    var title: String {
        switch self {
        case .demo: "本地演示"
        case .live: "DeepSeek Harness · 原会话"
        case .dsh: "DeepSeek Harness · ACP"
        case .trae: "TRAE · ACP"
        case .qoder: "Qoder · ACP"
        case .workbuddy: "WorkBuddy · 本地助理"
        }
    }
}
extension DesktopAction {
    var title: String {
        switch self {
        case .click: "点击控件"
        case .type: "插入文字"
        case .scrollUp: "向上滚动"
        case .scrollDown: "向下滚动"
        case .highlight: "圈出位置"
        }
    }
}
@Observable @MainActor final class Workspace {
    let bridge = Bridge()
    let voice: Dictation
    let overlay = Annotation()
    var session = AgentSession(binding: DemoAdapter().binding)
    var adapter: any AgentAdapter = DemoAdapter()
    var client: Client { Client(rawValue: session.binding.clientID) ?? .demo }
    var running: Bool { session.activeRequest != nil }
    var prompt = ""
    var status = "⌃⌥P 选取指针位置　·　⌃⌥R 听写"
    var busy = false
    var connecting = false
    var recordingLocale = "zh-CN"
    var target: PointerTarget?
    var gate = DesktopGate()
    var withImage = false
    var includeTarget = true
    var captureEnabled = false
    var sampling = false
    private var delayedPick: Task<Void, Never>?
    private var startVoice: Task<Void, Never>?
    var manualText = ""
    var errorText = ""
    private var runningTask: Task<Void, Never>?
    private var captureTask: Task<Void, Never>?
    private var expires: Task<Void, Never>?
    weak var window: NSWindow?

    init(voice: Dictation = Dictation()) {
        self.voice = voice
        bridge.desktop = { [weak self] packet in
            guard let self else { throw BridgeFailure("窗口不可用") }
            return try self.handleTool(packet)
        }
    }
    func setup(_ window: NSWindow) {
        self.window = window
        window.level = .floating
        window.collectionBehavior.insert(.moveToActiveSpace)
        if !HotKeys.shared.register({ [weak self] index in self?.hotkey(index) }) {
            status = "有快捷键被其他应用占用，可使用窗口按钮"
        }
    }
    func show() {
        guard let window else { return }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
    func hotkey(_ index: UInt32) {
        if window?.attachedSheet != nil && index != 3 { return }
        switch index {
        case 0: if window?.isKeyWindow == true { window?.orderOut(nil) } else { show() }
        case 1:
            pick()
            show()
        case 2:
            toggleVoice()
            show()
        default:
            stop()
            show()
        }
    }
    func toggleVoice() {
        if voice.listening {
            startVoice?.cancel()
            voice.stop()
            status = "听写已停止，确认草稿后发送"
            return
        }
        let prefix = prompt
        startVoice?.cancel()
        startVoice = Task { [self] in
            guard !Task.isCancelled else { return }
            await voice.start(
                locale: recordingLocale,
                onText: { [weak self] words in self?.prompt = prefix + words },
                onError: { [weak self] error in self?.status = error })
            if !Task.isCancelled && voice.listening { status = "正在听写，再按 ⌃⌥R 停止" }
        }
    }
    func connect(_ kind: Client, fields: [String: String]) async throws {
        guard !busy, !running, !connecting else { throw BridgeFailure("请先停止当前任务") }
        connecting = true
        defer { connecting = false }
        if kind == .demo {
            if client != .demo { _ = try? await bridge.call("disconnect") }
            adapter = DemoAdapter()
        } else {
            var args = fields
            args["kind"] = kind.rawValue
            let packet = try await bridge.call("connect", args)
            adapter = try ConnectedAdapter(kind: kind.rawValue, response: packet, bridge: bridge)
        }
        startVoice?.cancel()
        voice.stop()
        prompt = ""
        clearTarget()
        session = AgentSession(binding: adapter.binding)
        status = "已绑定 · " + kind.title
    }
    func submit() {
        guard !busy, !connecting, !sampling,
            !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }
        if running && client != .demo {
            if client == .live { revise("steer") }
            return
        }
        startVoice?.cancel()
        voice.stop()
        var text = prompt
        var image: Data?
        let sentTarget = includeTarget ? target?.id : nil
        if let target, includeTarget && client != .demo {
            guard !target.expired else {
                clearTarget()
                status = "目标过期，请重新取点"
                return
            }
            let actions =
                gate.allowsInput ? "highlight,click,type,scrollUp,scrollDown" : "highlight"
            text +=
                "\n\n" + target.context
                + "\n如需标注或建议单步操作，最后单独一行输出 JSON，允许 action 为 \(actions)。输入动作始终限原控件。标注坐标为相对区域左上角的 0 到 1 小数，可省略。示例 {\"target\":\"\(target.id)\",\"action\":\"highlight\",\"label\":\"这里\"}。type 使用 text 字段。"
            if withImage && (adapter as? ConnectedAdapter)?.images == true { image = target.image }
        }
        guard let request = session.submit(text, image: image) else { return }
        runningTask?.cancel()
        prompt = ""
        errorText = ""
        status = client == .demo ? "3 秒内可替换或按 Esc 停止" : "等待 \(client.title) 回复"
        runningTask = Task { [weak self, adapter] in
            do {
                let reply = try await adapter.send(request)
                guard let self, self.session.activeRequest?.id == request.id else { return }
                self.session.resolve(.success(reply), for: request)
                self.status = self.client == .demo ? "本机回显完成" : "已收到回复"
                if self.client != .demo, let sentTarget, sentTarget == self.target?.id,
                    let last = reply.split(separator: "\n").last,
                    let intent = try? JSONDecoder().decode(
                        DesktopIntent.self, from: Data(last.utf8))
                {
                    do { try self.propose(intent) } catch {
                        self.status = error.localizedDescription
                    }
                }
            } catch {
                guard let self, self.session.activeRequest?.id == request.id else { return }
                self.session.resolve(.failure(error), for: request)
                self.errorText = error.localizedDescription
                self.status = "请求失败"
            }
        }
    }
    func revise(_ mode: String) {
        guard let current = session.activeRequest?.id, let adapter = adapter as? ConnectedAdapter,
            !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }
        startVoice?.cancel()
        voice.stop()
        let instruction = prompt
        prompt = ""
        Task {
            do {
                let result = try await bridge.call(
                    mode, ["binding": adapter.key, "text": instruction])
                if session.activeRequest?.id == current { status = result.text ?? "已送达" }
            } catch {
                guard session.activeRequest?.id == current else { return }
                status = error.localizedDescription
                if prompt.isEmpty { prompt = instruction }
            }
        }
    }
    func stop() {
        let active = running
        session.stop()
        runningTask?.cancel()
        startVoice?.cancel()
        voice.stop()
        clearTarget()
        if busy { return }
        status = "本地已停止，旧请求和标注已失效"
        guard active, let connected = adapter as? ConnectedAdapter else { return }
        busy = true
        status = "本地已停止，等待宿主回执"
        Task {
            defer { busy = false }
            do {
                status = try await bridge.call("stop", ["binding": connected.key]).text ?? "已请求停止"
            } catch { status = "宿主停止未确认 · \(error.localizedDescription)" }
        }
    }
    func schedulePick(after delay: Duration = .seconds(3)) {
        delayedPick?.cancel()
        status = "请将指针移到目标上…"
        delayedPick = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.delayedPick = nil
            self?.pick()
        }
    }
    func clearTarget() {
        delayedPick?.cancel()
        captureTask?.cancel()
        expires?.cancel()
        sampling = false
        gate.stop()
        target = nil
        overlay.clear()
        withImage = false
        manualText = ""
    }
    func pick() {
        clearTarget()
        do {
            let sample = try PointerTarget()
            target = sample
            gate.bind(sample.id)
            includeTarget = true
            overlay.show(sample.point, label: sample.description)
            status = "已固定指针位置 · 90 秒有效"
            expires = Task { [weak self] in
                try? await Task.sleep(for: .seconds(90))
                guard !Task.isCancelled, self?.target?.id == sample.id else { return }
                self?.clearTarget()
                self?.status = "目标已过期，请重新取点"
            }
            guard captureEnabled, CGPreflightScreenCaptureAccess() else { return }
            sampling = true
            captureTask = Task {
                defer { if target?.id == sample.id { sampling = false } }
                do {
                    let (image, words) = try await sample.crop()
                    guard target?.id == sample.id, !Task.isCancelled else { return }
                    target?.image = image
                    target?.words = words
                } catch {
                    if target?.id == sample.id { status = "取屏失败 · " + error.localizedDescription }
                }
            }
        } catch { status = error.localizedDescription }
    }
    func toggleShare() {
        if gate.sharing {
            gate.share(false)
            status = "MCP 共享已撤销"
            return
        }
        guard let id = target?.id else { return }
        Task {
            do {
                _ = try await bridge.call("desktop")
                guard target?.id == id else { return }
                gate.share(true)
                status = "已共享给首个读取目标的本机 MCP 连接"
            } catch { status = error.localizedDescription }
        }
    }
    func handleTool(_ packet: Packet) throws -> [String: String] {
        guard let target, !target.expired, !sampling, let channel = packet.channel else {
            throw BridgeFailure("请先在 OpenSkydive 取点并共享")
        }
        if packet.tool == "openskydive_context", gate.claim(channel) {
            var result = ["text": target.context]
            if withImage { result["image"] = target.image?.base64EncodedString() }
            return result
        }
        guard gate.authorized(channel), packet.target == target.id else {
            throw BridgeFailure("目标或共享通道已失效")
        }
        let action: DesktopAction
        if packet.tool == "openskydive_highlight" {
            action = .highlight
        } else if packet.tool == "openskydive_propose",
            let parsed = DesktopAction(rawValue: packet.action ?? "")
        {
            action = parsed
        } else {
            throw BridgeFailure("未知操作")
        }
        try propose(
            .init(
                target: target.id, action: action, x: packet.x, y: packet.y, label: packet.label,
                text: packet.text))
        return ["text": action == .highlight ? "已显示标注" : "已提交用户审核，尚未执行"]
    }
    func propose(_ intent: DesktopIntent) throws {
        guard let target, !target.expired, gate.propose(intent) else {
            throw BridgeFailure("请检查目标、单步模式和待确认操作")
        }
        if intent.action == .highlight {
            overlay.show(target.annotationPoint(intent), label: intent.label ?? target.description)
            status = "已标注目标"
        } else {
            status = "确认后仅执行这一步"
            show()
        }
    }
    func confirm(_ action: DesktopIntent) {
        guard let target, gate.consume(action) else { return }
        clearTarget()
        do { status = try target.perform(action) } catch { status = error.localizedDescription }
    }
}
