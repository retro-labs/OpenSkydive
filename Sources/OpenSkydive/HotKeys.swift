// SPDX-License-Identifier: GPL-3.0-only

import AppKit
import Carbon.HIToolbox

@MainActor final class HotKeys {
    static let shared = HotKeys()
    private var handler: EventHandlerRef?
    private var keys = [EventHotKeyRef]()
    private var action: ((UInt32) -> Void)?
    func fire(_ key: UInt32) { action?(key) }
    func register(_ action: @escaping (UInt32) -> Void) -> Bool {
        self.action = action
        if handler != nil { return keys.count == 4 }
        var spec = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(
            GetApplicationEventTarget(),
            { _, event, _ in
                var hot = EventHotKeyID()
                guard let event,
                    GetEventParameter(
                        event, EventParamName(kEventParamDirectObject),
                        EventParamType(typeEventHotKeyID), nil, MemoryLayout<EventHotKeyID>.size,
                        nil, &hot) == noErr,
                    hot.signature == 0x4F53_4456
                else { return OSStatus(eventNotHandledErr) }
                let id = hot.id
                MainActor.assumeIsolated { HotKeys.shared.fire(id) }
                return noErr
            }, 1, &spec, nil, &handler)
        guard status == noErr else { return false }
        for (index, code) in [kVK_Space, kVK_ANSI_P, kVK_ANSI_R, kVK_ANSI_Period].enumerated() {
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature: 0x4F53_4456, id: UInt32(index))
            if RegisterEventHotKey(
                UInt32(code), UInt32(controlKey | optionKey), id, GetApplicationEventTarget(), 0,
                &ref) == noErr, let ref
            {
                keys.append(ref)
            }
        }
        return keys.count == 4
    }
}
