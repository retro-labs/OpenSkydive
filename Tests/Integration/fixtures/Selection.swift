// SPDX-License-Identifier: GPL-3.0-only
// The evaluation's independent ground truth. Only AppKit actions change the event log.
import AppKit

let application = NSApplication.shared
application.setActivationPolicy(.accessory)
let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 250),
                      styleMask: [.titled], backing: .buffered, defer: false)
window.title = "OpenSkydive · 地区筛选评测"
window.collectionBehavior = [.stationary, .canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
// Keep the whole fixture away from status banners and the center of the active desktop.
let visible = NSScreen.main!.visibleFrame
window.setFrameOrigin(NSPoint(x: visible.minX + 48, y: visible.minY + 60))
let content = window.contentView!
let hint = NSTextField(labelWithString: "")
hint.frame = NSRect(x: 30, y: 180, width: 420, height: 44)
hint.font = .systemFont(ofSize: 26, weight: .bold)
content.addSubview(hint)

final class Recorder: NSObject {
    var events = [String]()
    @objc func selected(_ sender: NSButton) { events.append(sender.title) }
}
let recorder = Recorder()
let buttons = ["华东", "西北", "华南", "东北", "华北", "西南"].enumerated().map { index, name in
    let button = NSButton(checkboxWithTitle: name, target: recorder, action: #selector(Recorder.selected))
    button.frame = NSRect(x: 32 + (index % 3) * 146, y: 108 - (index / 3) * 66, width: 122, height: 40)
    button.font = .systemFont(ofSize: 20)
    button.controlSize = .large
    content.addSubview(button)
    return button
}
window.orderFrontRegardless()
func reply(_ object: [String: Any]) {
    let data = try! JSONSerialization.data(withJSONObject: object)
    FileHandle.standardOutput.write(data + Data([10]))
}
let rect = window.frame
reply(["window": window.windowNumber, "x": rect.minX, "y": NSScreen.screens[0].frame.maxY - rect.maxY,
       "width": rect.width, "height": rect.height])
DispatchQueue.global().async {
    while let command = readLine() {
        DispatchQueue.main.async {
            if command.hasPrefix("reset ") {
                hint.stringValue = String(command.dropFirst(6))
                buttons.forEach { $0.state = .off }
                recorder.events.removeAll()
                window.orderFrontRegardless()
                window.display()
            }
            var state: [String: Any] = ["events": recorder.events,
                                        "selected": buttons.filter { $0.state == .on }.map { $0.title },
                                        "visible": window.occlusionState.contains(.visible)]
            if command.hasPrefix("reset ") { state["window"] = window.windowNumber }
            reply(state)
        }
    }
    DispatchQueue.main.async { application.terminate(nil) }
}
application.run()
