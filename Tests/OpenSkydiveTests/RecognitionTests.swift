// SPDX-License-Identifier: GPL-3.0-only

import AppKit
import OpenSkydiveCore
import Testing

@testable import OpenSkydive

#if DEBUG
    @Test @MainActor func syntheticImageUsesRealVisionAndNormalizedLocation() async throws {
        let sample = PointerTarget(testPoint: .init(x: 90, y: 60))
        let intent = DesktopIntent(target: sample.id, action: .highlight, x: 0.75, y: 0.5)
        #expect(sample.annotationPoint(intent) == CGPoint(x: 390, y: 150))
        let bitmap = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 900, pixelsHigh: 240, bitsPerSample: 8,
                samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                bytesPerRow: 0, bitsPerPixel: 0))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        NSColor.white.setFill()
        NSRect(x: 0, y: 0, width: 900, height: 240).fill()
        ("TOTAL 12345" as NSString).draw(
            at: .init(x: 40, y: 80),
            withAttributes: [.font: NSFont.systemFont(ofSize: 80), .foregroundColor: NSColor.black])
        NSGraphicsContext.restoreGraphicsState()
        let jpeg = try #require(
            bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.9]))
        let text = try await Task.detached { try PointerTarget.recognize(jpeg) }.value
        #expect(text.contains("12345"))
    }
#endif
