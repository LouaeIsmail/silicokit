#!/usr/bin/env swift
// Renders SilicoKit's compact Retina macOS DMG installer background (@1x 600x380 and @2x 1200x760)
// matching assets/brand/dmg-background.svg using native CoreGraphics / SF Pro typography.
// Uses a restrained dark graphite #1F2328 top header band over a crisp off-white #F7F8F9 drag surface
// so macOS Finder's black icon labels ("SilicoKit", "Applications") maintain >15:1 contrast.

import AppKit
import CoreGraphics
import Foundation

func hexColor(_ hex: UInt32, alpha: CGFloat = 1.0) -> NSColor {
    let r = CGFloat((hex >> 16) & 0xFF) / 255.0
    let g = CGFloat((hex >> 8) & 0xFF) / 255.0
    let b = CGFloat(hex & 0xFF) / 255.0
    return NSColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

func renderBackground(scale: Int, outputPath: String) throws {
    let width = 600
    let height = 380
    let pxWidth = width * scale
    let pxHeight = height * scale

    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: pxWidth,
        pixelsHigh: pxHeight,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .calibratedRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else {
        throw NSError(domain: "SilicoKitDmgBg", code: 1, userInfo: [NSLocalizedDescriptionKey: "Failed to allocate bitmap"])
    }
    rep.size = NSSize(width: width, height: height)

    guard let baseCtx = NSGraphicsContext(bitmapImageRep: rep) else {
        throw NSError(domain: "SilicoKitDmgBg", code: 2, userInfo: [NSLocalizedDescriptionKey: "Failed to create graphics context"])
    }
    let ctx = NSGraphicsContext(cgContext: baseCtx.cgContext, flipped: true)

    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = ctx
    let cg = ctx.cgContext
    cg.setAllowsAntialiasing(true)
    cg.setShouldAntialias(true)
    cg.setAllowsFontSmoothing(true)
    cg.setShouldSmoothFonts(true)

    // Flip CTM to match flipped: true NSGraphicsContext (y=0 at top)
    cg.translateBy(x: 0, y: CGFloat(height))
    cg.scaleBy(x: 1, y: -1)

    // 1. Crisp off-white #F7F8F9 drag surface
    hexColor(0xF7F8F9).setFill()
    cg.fill(CGRect(x: 0, y: 0, width: width, height: height))

    // 2. Compact dark graphite #1F2328 top brand header band + subtle bottom hairline
    hexColor(0x1F2328).setFill()
    cg.fill(CGRect(x: 0, y: 0, width: width, height: 78))
    hexColor(0xD0D7DE).setFill()
    cg.fill(CGRect(x: 0, y: 78, width: width, height: 1))

    // 3. Crisp pure white drop-zone frames around icon positions (165, 195) and (435, 195)
    let leftSlot = NSBezierPath(roundedRect: NSRect(x: 101, y: 131, width: 128, height: 128), xRadius: 20, yRadius: 20)
    let rightSlot = NSBezierPath(roundedRect: NSRect(x: 371, y: 131, width: 128, height: 128), xRadius: 20, yRadius: 20)
    hexColor(0xFFFFFF).setFill()
    leftSlot.fill()
    rightSlot.fill()
    hexColor(0xD8DEE4).setStroke()
    leftSlot.lineWidth = 1.0
    rightSlot.lineWidth = 1.0
    leftSlot.stroke()
    rightSlot.stroke()

    // 4. Subtle restrained arrow pointing from left icon slot to right Applications slot
    let arrow = NSBezierPath()
    arrow.lineWidth = 2.0
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.move(to: NSPoint(x: 268, y: 195))
    arrow.line(to: NSPoint(x: 332, y: 195))
    arrow.move(to: NSPoint(x: 322, y: 186))
    arrow.line(to: NSPoint(x: 333, y: 195))
    arrow.line(to: NSPoint(x: 322, y: 204))
    hexColor(0x6E7781).setStroke()
    arrow.stroke()

    // Helper for centered text drawing in flipped coordinates
    func drawCenteredText(_ text: String, yTop: CGFloat, font: NSFont, color: NSColor, kern: CGFloat = 0) {
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = .center
        var attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: color,
            .paragraphStyle: paragraph,
        ]
        if kern != 0 {
            attrs[.kern] = kern
        }
        let attrStr = NSAttributedString(string: text, attributes: attrs)
        let size = attrStr.size()
        let rect = NSRect(x: 0, y: yTop, width: CGFloat(width), height: ceil(size.height) + 4)
        attrStr.draw(in: rect)
    }

    // 5. Top centered bold white title: SilicoKit
    drawCenteredText(
        "SilicoKit",
        yTop: 15,
        font: NSFont.systemFont(ofSize: 23, weight: .bold),
        color: hexColor(0xFFFFFF),
        kern: -0.35
    )

    // 6. Top centered restrained subtitle
    drawCenteredText(
        "Local Scientific Workbench",
        yTop: 45,
        font: NSFont.systemFont(ofSize: 12, weight: .regular),
        color: hexColor(0x9CA6B0),
        kern: -0.05
    )

    // 7. Bottom centered slate-gray caption on light surface
    drawCenteredText(
        "Drag SilicoKit to Applications to install.",
        yTop: 333,
        font: NSFont.systemFont(ofSize: 12.5, weight: .regular),
        color: hexColor(0x57606A)
    )

    NSGraphicsContext.restoreGraphicsState()

    guard let pngData = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "SilicoKitDmgBg", code: 3, userInfo: [NSLocalizedDescriptionKey: "Failed to encode PNG"])
    }
    try pngData.write(to: URL(fileURLWithPath: outputPath))
}

let args = CommandLine.arguments
let outDir = args.count > 1 ? args[1] : "assets/brand"
try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
let png1x = (outDir as NSString).appendingPathComponent("dmg-background-1x.png")
let png2x = (outDir as NSString).appendingPathComponent("dmg-background-2x.png")
try renderBackground(scale: 1, outputPath: png1x)
try renderBackground(scale: 2, outputPath: png2x)
print("Rendered \(png1x) and \(png2x)")
