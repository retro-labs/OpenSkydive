// SPDX-License-Identifier: GPL-3.0-only

import OpenSkydiveCore
import Testing

struct DesktopGateTests {
    let click = DesktopIntent(target: "one", action: .click)
    @Test func guidanceDisallowsInputAndRestrictsCoordinates() {
        var gate = DesktopGate()
        gate.bind("one")
        let blocked = gate.propose(click)
        let highlighted = gate.propose(.init(target: "one", action: .highlight, x: 0.4, y: 0.9))
        #expect(!blocked && highlighted && gate.pending == nil)
        #expect(!DesktopIntent(target: "one", action: .highlight, x: 0.2).valid)
        #expect(!DesktopIntent(target: "one", action: .highlight, x: 1.2, y: 0.8).valid)
        #expect(!DesktopIntent(target: "one", action: .click, x: 0.5, y: 0.5).valid)
        #expect(!DesktopIntent(target: "one", action: .type, text: "").valid)
    }
    @Test func stopOrRebindingInvalidatesPendingInputAndMCP() {
        var gate = DesktopGate()
        gate.bind("one")
        gate.share(true)
        let first = gate.claim("local")
        let second = gate.claim("other")
        #expect(first && !second)
        gate.enableInput(true)
        _ = gate.propose(click)
        gate.stop()
        #expect(!gate.authorized("local") && gate.pending == nil)
        gate.bind("two")
        gate.enableInput(true)
        let late = gate.propose(click)
        let stale = gate.consume(click)
        #expect(!late && !stale)
    }
    @Test func confirmationOnlyConsumesOneUnchangedAction() {
        var gate = DesktopGate()
        gate.bind("one")
        gate.enableInput(true)
        let first = gate.propose(click)
        let second = gate.propose(.init(target: "one", action: .scrollDown))
        let changed = gate.consume(.init(target: "one", action: .scrollUp))
        let ok = gate.consume(click)
        let again = gate.consume(click)
        #expect(first && !second && !changed && ok && !again)
        #expect(gate.target == nil)
    }
}
