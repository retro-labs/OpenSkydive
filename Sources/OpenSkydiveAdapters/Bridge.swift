// SPDX-License-Identifier: GPL-3.0-only

import Darwin
import Foundation
import OpenSkydiveCore

public struct BridgeFailure: LocalizedError, Sendable {
    public let errorDescription: String?
    public init(_ text: String) { errorDescription = text }
}

public struct HostSession: Decodable, Identifiable, Sendable {
    public let host, sessionId, title: String
    public let running: Bool
    public var id: String { host + "/" + sessionId }
}
public struct Packet: Decodable, Sendable {
    public let id: String
    public let error, text, binding, sessionId, event, tool, channel, target, action, label: String?
    public let x, y: Double?
    public let images: Bool?
    public let sessions: [HostSession]?
}

// Each child gets its own blocking reader. FileHandle.AsyncBytes can serialize unrelated
// pipes behind one idle descriptor. Keep complete UTF-8 frames across read boundaries.
public func pipeLines(_ reader: FileHandle) -> AsyncThrowingStream<String, any Error> {
    AsyncThrowingStream { continuation in
        DispatchQueue(label: "org.openskydive.reader").async {
            var pending = Data()
            do {
                var buffer = [UInt8](repeating: 0, count: 65536)
                while true {
                    let count = Darwin.read(reader.fileDescriptor, &buffer, 65536)
                    if count == -1 && errno == EINTR { continue }
                    guard count >= 0 else { throw BridgeFailure("读取进程管道失败") }
                    if count == 0 { break }
                    pending.append(contentsOf: buffer.prefix(count))
                    guard pending.count <= 12_000_000 else { throw BridgeFailure("连接器消息过大") }
                    while let end = pending.firstIndex(of: 10) {
                        let line = String(decoding: pending[..<end], as: UTF8.self)
                        pending.removeSubrange(...end)
                        if case .terminated = continuation.yield(line) { return }
                    }
                }
                continuation.finish()
            } catch { continuation.finish(throwing: error) }
        }
    }
}

@MainActor public final class Bridge {
    public var desktop: ((Packet) throws -> [String: String])?
    private var process: Process?
    private var input: FileHandle?
    private var background: Task<Void, Never>?
    private var waiting = [String: CheckedContinuation<Packet, any Error>]()
    private let writer = DispatchQueue(label: "org.openskydive.pipe")
    public init() {}
    public static var directory: URL {
        let bundled = Bundle.main.bundleURL.appendingPathComponent(
            "Contents/Resources/Integrations")
        if FileManager.default.fileExists(atPath: bundled.path) { return bundled }
        return URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent(
                "Integrations")
    }
    public static var paths: [String] {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let nvm = home + "/.nvm/versions/node/"
        let versions = (try? FileManager.default.contentsOfDirectory(atPath: nvm)) ?? []
        return (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":").map(
            String.init
        ).filter { $0.hasPrefix("/") } + [
            "/opt/homebrew/bin", "/usr/local/bin", home + "/.local/bin", home + "/.trae/bin",
            home + "/.qoder/bin",
        ]
            + versions.sorted { $0.compare($1, options: .numeric) == .orderedDescending }.map {
                nvm + $0 + "/bin"
            }
    }
    public static var node: String? {
        paths.map { $0 + "/node" }.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
    private func start() throws {
        guard process == nil else { return }
        guard let node = Self.node else { throw BridgeFailure("找不到 Node.js，请安装 Node.js 22 或更新版本") }
        let child = Process()
        let stdin = Pipe()
        let stdout = Pipe()
        child.executableURL = URL(fileURLWithPath: node)
        child.arguments = [Self.directory.appendingPathComponent("bridge.mjs").path]
        var env = ProcessInfo.processInfo.environment
        env["PATH"] = Self.paths.joined(separator: ":")
        child.environment = env
        child.standardInput = stdin
        child.standardOutput = stdout
        try child.run()
        process = child
        input = stdin.fileHandleForWriting
        background = Task { [weak self, reader = stdout.fileHandleForReading] in
            do {
                for try await line in pipeLines(reader) {
                    let packet = try JSONDecoder().decode(Packet.self, from: Data(line.utf8))
                    guard let self, self.process === child else { break }
                    self.receive(packet)
                }
            } catch { if child.isRunning { child.terminate() } }
            if self?.process === child { self?.reset() }
        }
    }
    public func reset() {
        background?.cancel()
        background = nil
        if let input { writer.async { try? input.close() } }
        input = nil
        process = nil
        let jobs = waiting
        waiting.removeAll()
        for job in jobs.values { job.resume(throwing: BridgeFailure("连接器已退出，请重新连接")) }
    }
    private func write(_ fields: [String: String]) throws {
        guard let input else { throw BridgeFailure("未连接") }
        var data = try JSONEncoder().encode(fields)
        data.append(10)
        writer.async { [data, weak self] in
            do { try input.write(contentsOf: data) } catch {
                Task { @MainActor in if self?.input === input { self?.reset() } }
            }
        }
    }
    public func call(_ method: String, _ fields: [String: String] = [:]) async throws -> Packet {
        try Task.checkCancellation()
        try start()
        let id = UUID().uuidString
        var payload = fields
        payload["id"] = id
        payload["method"] = method
        try write(payload)
        return try await withCheckedThrowingContinuation { waiting[id] = $0 }
    }
    private func receive(_ packet: Packet) {
        if packet.event == "desktop" {
            var result: [String: String]
            do { result = try desktop?(packet) ?? ["error": "桌面服务不可用"] } catch {
                result = ["error": error.localizedDescription]
            }
            result["method"] = "answer"
            result["id"] = packet.id
            try? write(result)
        } else if let waiter = waiting.removeValue(forKey: packet.id) {
            if let message = packet.error {
                waiter.resume(throwing: BridgeFailure(message))
            } else {
                waiter.resume(returning: packet)
            }
        }
    }
}

public struct ConnectedAdapter: AgentAdapter {
    public let binding: SessionBinding
    public let key: String
    public let images: Bool
    public let bridge: Bridge
    public init(kind: String, response: Packet, bridge: Bridge) throws {
        guard let id = response.sessionId, let key = response.binding else {
            throw BridgeFailure("未取得绑定信息")
        }
        binding = SessionBinding(clientID: kind, sessionID: id)
        self.key = key
        images = response.images == true
        self.bridge = bridge
    }
    public func send(_ request: AgentRequest) async throws -> String {
        guard request.binding == binding else { throw BridgeFailure("会话已更换") }
        try Task.checkCancellation()
        var payload = ["binding": key, "text": request.text]
        if let image = request.image, images { payload["image"] = image.base64EncodedString() }
        let reply = try await bridge.call("send", payload)
        return reply.text ?? ""
    }
}
