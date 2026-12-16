// SPDX-License-Identifier: GPL-3.0-only

import SwiftUI

@main
struct OpenSkydiveApp: App {
    @State private var workspace = Workspace()
    var body: some Scene {
        Window("OpenSkydive", id: "session") {
            SessionView(model: workspace)
                .background(WindowReader(setup: workspace.setup))
                .onReceive(
                    NotificationCenter.default.publisher(
                        for: NSApplication.willTerminateNotification)
                ) { _ in
                    workspace.stop()
                    workspace.bridge.reset()
                }
        }
        .windowResizability(.contentSize)
    }
}
private struct WindowReader: NSViewRepresentable {
    let setup: (NSWindow) -> Void
    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        DispatchQueue.main.async { if let window = view.window { setup(window) } }
        return view
    }
    func updateNSView(_ nsView: NSView, context: Context) {}
}
