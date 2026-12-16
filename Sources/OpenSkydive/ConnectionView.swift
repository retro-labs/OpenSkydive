// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveAdapters
import SwiftUI

struct ConnectionView: View {
    @Environment(\.dismiss) private var dismiss
    @Bindable var model: Workspace
    @State private var kind = Client.live
    @State private var token = ""
    @State private var folder = ""
    @State private var selected = ""
    @State private var sessions = [HostSession]()
    @State private var message = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("连接 Agent").font(.title2.bold())
            Picker("连接方式", selection: $kind) {
                ForEach(Client.allCases, id: \.self) { Text($0.title).tag($0) }
            }.onChange(of: kind) {
                message = ""
                token = ""
            }
            switch kind {
            case .demo: Text("本地回显，不调用模型。")
            case .live:
                Text("在 DSH 宿主中启用 OpenSkydive 插件，打开目标会话并刷新。")
                HStack {
                    Picker("活动会话", selection: $selected) {
                        Text("请选择会话").tag("")
                        ForEach(sessions) { session in
                            Text(
                                "\(session.title)  \(session.sessionId) \(session.running ? "· 忙碌" : "")"
                            ).tag(session.id)
                        }
                    }
                    Button("刷新") { Task { await refresh() } }
                }
            case .workbuddy:
                Text("通过 WorkBuddy OpenAPI 发送至本地助理渠道。令牌仅在本次连接中使用，停止只结束本地等待。")
                SecureField("WorkBuddy access token", text: $token)
            default:
                Text("通过本机命令行创建独立 ACP 会话。请先在终端登录对应客户端，并选择本次任务的工作目录。")
                HStack {
                    Text(folder.isEmpty ? "未选择工作目录" : folder).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Button("选择目录…") {
                        let dialog = NSOpenPanel()
                        dialog.canChooseDirectories = true
                        dialog.canChooseFiles = false
                        if dialog.runModal() == .OK, let url = dialog.url { folder = url.path }
                    }
                }
            }
            if !message.isEmpty {
                Text(message).foregroundStyle(.secondary).textSelection(.enabled)
            }
            HStack {
                if model.connecting { ProgressView().controlSize(.small) }
                Spacer()
                Button("取消") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("连接") { Task { await connect() } }.keyboardShortcut(.defaultAction).disabled(
                    !ready)
            }
        }.padding(22).frame(width: 485).disabled(model.connecting).interactiveDismissDisabled(
            model.connecting
        )
        .task { await refresh() }
    }
    private var ready: Bool {
        switch kind {
        case .demo: true
        case .live: sessions.contains { $0.id == selected }
        case .workbuddy: !token.isEmpty
        default: !folder.isEmpty
        }
    }
    private func refresh() async {
        selected = ""
        do {
            let items = try await model.bridge.call("sessions").sessions ?? []
            guard kind == .live else { return }
            sessions = items
            message = items.isEmpty ? "未找到会话，请确认宿主已加载插件。" : ""
        } catch { message = error.localizedDescription }
    }
    private func connect() async {
        var args = [String: String]()
        if let live = sessions.first(where: { $0.id == selected }), kind == .live {
            args = ["host": live.host, "sessionId": live.sessionId]
        }
        if kind == .workbuddy { args["token"] = token }
        if !folder.isEmpty { args["cwd"] = folder }
        do {
            try await model.connect(kind, fields: args)
            dismiss()
        } catch { message = error.localizedDescription }
    }
}
