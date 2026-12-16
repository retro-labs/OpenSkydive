// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveAdapters
import OpenSkydiveCore
import SwiftUI

struct SessionView: View {
    @Bindable var model: Workspace
    @State private var connecting = false
    @FocusState private var editing: Bool
    @State private var pendingAction = DesktopAction.click
    @State private var preview = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Image(systemName: "paperplane.circle.fill").font(.title).foregroundStyle(
                    Color.accentColor)
                VStack(alignment: .leading, spacing: 2) {
                    Text(model.client.title).font(.headline)
                    Text(
                        model.client == .demo ? "离线回显 · 不会发送给外部服务" : model.session.binding.sessionID
                    )
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).textSelection(.enabled)
                }
                Spacer()
                Button("连接 Agent") { connecting = true }.disabled(model.running || model.busy)
                settings
            }
            Divider()
            if let target = model.target { targetView(target) } else { pickBar }
            GroupBox {
                status.frame(maxWidth: .infinity, minHeight: 55, alignment: .leading).padding(6)
            }
            if let intent = model.gate.pending { review(intent) }
            HStack(spacing: 8) {
                Button {
                    model.toggleVoice()
                } label: {
                    Label(
                        model.voice.listening ? "结束听写" : "听写",
                        systemImage: model.voice.listening ? "waveform.circle.fill" : "mic.fill"
                    ).foregroundStyle(model.voice.listening ? Color.red : Color.primary)
                }
                TextField(model.voice.listening ? "正在听写…" : "输入指令，按回车发送", text: $model.prompt)
                    .focused($editing).onSubmit { send() }.disabled(model.voice.listening)
                if model.running && model.client == .live {
                    Button("排队") { model.revise("queue") }.disabled(empty)
                }
                Button(
                    model.running
                        ? (model.client == .live ? "改口" : model.client == .demo ? "替换" : "等待")
                        : "发送"
                ) { send() }
                .buttonStyle(.borderedProminent)
                .disabled(
                    empty || model.busy || model.sampling
                        || (model.running && ![.demo, .live].contains(model.client)))
                Button("停止", role: .destructive) { stop() }.keyboardShortcut(.cancelAction)
                    .disabled(model.busy)
            }.controlSize(.large)
            HStack {
                Text(model.status).lineLimit(2).textSelection(.enabled)
                Spacer()
                Text("⌃⌥. 停止").fixedSize()
            }.font(.caption).foregroundStyle(.secondary)
        }
        .padding(18).frame(width: 580)
        .onAppear { editing = true }
        .onDisappear { stop() }
        .sheet(isPresented: $connecting) { ConnectionView(model: model) }
    }
    private var empty: Bool { model.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    private func send() {
        model.submit()
        editing = true
    }
    private func stop() {
        model.stop()
    }
    private var settings: some View {
        Menu {
            Picker("听写语言", selection: $model.recordingLocale) {
                Text("普通话").tag("zh-CN")
                Text("English").tag("en-US")
            }
            Toggle(
                "局部截图和文字识别",
                isOn: Binding(
                    get: { model.captureEnabled },
                    set: { enabled in
                        model.clearTarget()
                        model.captureEnabled =
                            enabled
                            && (CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess())
                        if enabled && !model.captureEnabled {
                            model.status = "请在系统设置中允许屏幕录制后重新打开应用"
                        }
                    }))
            Button("检查辅助功能权限") {
                let options = ["AXTrustedCheckOptionPrompt": true] as CFDictionary
                model.status =
                    AXIsProcessTrustedWithOptions(options) ? "辅助功能可用" : "请为 OpenSkydive 开启辅助功能并重新取点"
            }
            Divider()
            Button("复制 MCP 配置") {
                guard let node = Bridge.node else {
                    model.status = "需要 Node.js 22 或更新版本"
                    return
                }
                let script = Bridge.directory.appendingPathComponent("mcp.mjs").path
                let config =
                    ["mcpServers": ["openskydive": ["command": node, "args": [script]]]]
                    as [String: Any]
                if let data = try? JSONSerialization.data(
                    withJSONObject: config, options: [.prettyPrinted, .withoutEscapingSlashes])
                {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(
                        String(decoding: data, as: UTF8.self), forType: .string)
                    model.status = "已复制 MCP 配置 · 取点后可共享"
                }
            }
        } label: {
            Image(systemName: "slider.horizontal.3")
        }.menuStyle(.borderlessButton).fixedSize()
            .accessibilityLabel("语音、桌面权限和 MCP 设置")
    }
    private var pickBar: some View {
        HStack {
            Image(systemName: "scope").font(.title2).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 3) {
                Text("指向一个控件，按 ⌃⌥P 取点").fontWeight(.medium)
                Text(model.captureEnabled ? "将读取指针周围的画面和文字" : "只记录位置与可用的控件信息，截图已关闭").font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button("3 秒后取点") { model.schedulePick() }
        }
    }
    @ViewBuilder private func targetView(_ target: PointerTarget) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack {
                Image(systemName: "scope").foregroundStyle(.orange)
                Text(target.description).fontWeight(.medium).lineLimit(1)
                Spacer()
                if model.sampling { ProgressView().controlSize(.small) }
                Button("标注") { model.overlay.show(target.point, label: target.description) }
                Button("清除") { model.clearTarget() }
            }
            if let image = target.image, let thumb = NSImage(data: image) {
                DisclosureGroup("预览截图与识别结果", isExpanded: $preview) {
                    HStack {
                        Image(nsImage: thumb).resizable().scaledToFit().frame(
                            maxWidth: 215, maxHeight: 115)
                        ScrollView {
                            Text(target.words.isEmpty ? "没有识别到文字" : target.words).font(.caption)
                                .textSelection(.enabled)
                        }.frame(height: 100)
                    }
                }
            }
            HStack {
                Toggle("附带目标描述", isOn: $model.includeTarget).disabled(model.client == .demo)
                if target.image != nil {
                    Toggle("含截图", isOn: $model.withImage).disabled(model.gate.sharing)
                        .accessibilityLabel("在支持图片的 ACP 或 MCP 共享中包含截图")
                }
                Spacer()
                Button(model.gate.sharing ? "撤销 MCP 共享" : "共享给 MCP") { model.toggleShare() }
                    .disabled(model.sampling)
                Toggle(
                    "单步操作",
                    isOn: Binding(
                        get: { model.gate.allowsInput }, set: { model.gate.enableInput($0) })
                ).toggleStyle(.switch).controlSize(.small)
            }.font(.callout)
            if model.gate.allowsInput && model.gate.pending == nil {
                HStack {
                    Picker("动作", selection: $pendingAction) {
                        ForEach(DesktopAction.allCases.filter { $0 != .highlight }, id: \.self) {
                            Text($0.title).tag($0)
                        }
                    }.labelsHidden().fixedSize()
                    if pendingAction == .type {
                        TextField("插入的文字", text: $model.manualText)
                    } else {
                        Text("只操作本次取点的控件").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("预览一步") {
                        do {
                            try model.propose(
                                .init(
                                    target: target.id, action: pendingAction,
                                    text: pendingAction == .type ? model.manualText : nil))
                        } catch { model.status = error.localizedDescription }
                    }
                }
            }
        }
    }
    private func review(_ action: DesktopIntent) -> some View {
        HStack {
            Label(action.action.title, systemImage: "hand.raised").fontWeight(.medium)
            if let text = action.text {
                ScrollView { Text(verbatim: text).textSelection(.enabled) }.frame(maxHeight: 60)
            }
            Spacer()
            Button("拒绝") {
                model.gate.reject()
                model.status = "已拒绝操作"
            }
            Button("确认执行一次") { model.confirm(action) }.buttonStyle(.borderedProminent).tint(.orange)
        }
    }
    @ViewBuilder private var status: some View {
        switch model.session.state {
        case .idle:
            VStack(alignment: .leading, spacing: 5) {
                Text(model.client == .demo ? "试试中途改口" : "已连接，可以输入指令").font(.headline)
                Text(
                    model.client == .demo
                        ? "发送后 3 秒内可替换内容。连接 Agent 后使用真实会话。" : "取点后可附带目标描述。每个桌面操作都需要你确认。"
                )
                .foregroundStyle(.secondary)
            }
        case .running(let request):
            HStack {
                ProgressView().controlSize(.small)
                Text(verbatim: request.text).lineLimit(2)
            }
        case .completed(let reply):
            ScrollView {
                Text(verbatim: reply)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
            }.frame(minHeight: 55, idealHeight: 110, maxHeight: 110)
        case .stopped: Label("已停止本地任务", systemImage: "stop.circle")
        case .failed:
            Text(model.errorText).textSelection(.enabled).foregroundStyle(.red).lineLimit(4)
        }
    }
}
