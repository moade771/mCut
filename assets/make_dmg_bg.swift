#!/usr/bin/env swift
// Generates assets/dmg-bg.png (660x400) and assets/dmg-bg@2x.png (1320x800)
// for the mCut macOS DMG installer window.
import Cocoa
import CoreGraphics

let outDir = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "assets"

func render(width: Int, height: Int, scale: CGFloat, to path: String) {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: width,
        pixelsHigh: height,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: width * 4,
        bitsPerPixel: 32
    )!
    rep.size = NSSize(width: CGFloat(width) / scale, height: CGFloat(height) / scale)

    NSGraphicsContext.saveGraphicsState()
    let nsCtx = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = nsCtx
    let ctx = nsCtx.cgContext
    let cs = CGColorSpaceCreateDeviceRGB()

    // Work in logical 660x400 top-down coordinates
    // (NSGraphicsContext(bitmapImageRep:) already scales pixelsWide/size.width automatically.)
    let W: CGFloat = 660.0
    let H: CGFloat = 400.0
    ctx.translateBy(x: 0, y: H)
    ctx.scaleBy(x: 1, y: -1)
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    func col(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> CGColor {
        CGColor(colorSpace: cs, components: [r / 255.0, g / 255.0, b / 255.0, a])!
    }

    // 1. Deep midnight-charcoal background gradient (matches mCut Dark + Midnight Blue themes)
    let bgGrad = CGGradient(
        colorsSpace: cs,
        colors: [
            col(18, 22, 34),
            col(14, 17, 26),
            col(10, 13, 21),
        ] as CFArray,
        locations: [0.0, 0.55, 1.0]
    )!
    ctx.drawLinearGradient(
        bgGrad,
        start: CGPoint(x: W * 0.25, y: 0),
        end: CGPoint(x: W * 0.75, y: H),
        options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
    )

    // 2. Soft ambient blue/indigo radial halos behind the two icon positions
    let topGlow = CGGradient(
        colorsSpace: cs,
        colors: [col(62, 134, 245, 0.34), col(44, 96, 200, 0.12), col(18, 24, 40, 0.0)] as CFArray,
        locations: [0.0, 0.45, 1.0]
    )!
    ctx.drawRadialGradient(
        topGlow,
        startCenter: CGPoint(x: 175, y: 175),
        startRadius: 0,
        endCenter: CGPoint(x: 175, y: 175),
        endRadius: 185,
        options: [.drawsAfterEndLocation]
    )

    let rightGlow = CGGradient(
        colorsSpace: cs,
        colors: [col(72, 172, 250, 0.20), col(44, 116, 216, 0.06), col(18, 24, 40, 0.0)] as CFArray,
        locations: [0.0, 0.45, 1.0]
    )!
    ctx.drawRadialGradient(
        rightGlow,
        startCenter: CGPoint(x: 485, y: 175),
        startRadius: 0,
        endCenter: CGPoint(x: 485, y: 175),
        endRadius: 175,
        options: [.drawsAfterEndLocation]
    )

    // 3. Subtle floating timeline/cloud-like ribbon pills in upper space (echoing mCut's timeline clips)
    func drawPill(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ alpha: CGFloat, tintBlue: Bool) {
        let rect = CGRect(x: x, y: y, width: w, height: h)
        let path = CGPath(roundedRect: rect, cornerWidth: h / 2, cornerHeight: h / 2, transform: nil)
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        let g = CGGradient(
            colorsSpace: cs,
            colors: tintBlue
                ? [col(84, 152, 245, alpha), col(36, 78, 156, alpha * 0.35)] as CFArray
                : [col(130, 148, 190, alpha * 0.85), col(60, 74, 110, alpha * 0.25)] as CFArray,
            locations: [0.0, 1.0]
        )!
        ctx.drawLinearGradient(g, start: CGPoint(x: x, y: y), end: CGPoint(x: x, y: y + h), options: [])
        ctx.restoreGState()
    }
    drawPill(46, 56, 134, 16, 0.14, tintBlue: true)
    drawPill(192, 56, 78, 16, 0.09, tintBlue: false)
    drawPill(446, 48, 110, 14, 0.11, tintBlue: true)
    drawPill(568, 48, 56, 14, 0.07, tintBlue: false)
    drawPill(526, 92, 92, 12, 0.08, tintBlue: false)
    drawPill(30, 92, 64, 12, 0.07, tintBlue: false)

    // 4. Subtle timeline ruler ticks along the very top edge
    ctx.saveGState()
    ctx.setStrokeColor(col(150, 178, 225, 0.08))
    ctx.setLineWidth(1.0)
    var tx: CGFloat = 16
    var ti = 0
    while tx < W - 16 {
        let th: CGFloat = (ti % 5 == 0) ? 10.0 : 5.0
        ctx.move(to: CGPoint(x: tx, y: 12))
        ctx.addLine(to: CGPoint(x: tx, y: 12 + th))
        tx += 14
        ti += 1
    }
    ctx.strokePath()
    ctx.restoreGState()

    // 5. Layered translucent dark-blue waves across the lower half (Firefox-inspired depth)
    func drawWave(yBase: CGFloat, amp1: CGFloat, amp2: CGFloat, phase: CGFloat, topC: CGColor, botC: CGColor) {
        let p = CGMutablePath()
        p.move(to: CGPoint(x: 0, y: H))
        p.addLine(to: CGPoint(x: 0, y: yBase))
        let steps = 80
        for i in 0...steps {
            let t = CGFloat(i) / CGFloat(steps)
            let x = t * W
            let y = yBase + sin(t * .pi * 2.0 + phase) * amp1 + cos(t * .pi * 3.5 + phase * 1.4) * amp2
            p.addLine(to: CGPoint(x: x, y: y))
        }
        p.addLine(to: CGPoint(x: W, y: H))
        p.closeSubpath()
        ctx.saveGState()
        ctx.addPath(p)
        ctx.clip()
        let wg = CGGradient(colorsSpace: cs, colors: [topC, botC] as CFArray, locations: [0.0, 1.0])!
        ctx.drawLinearGradient(wg, start: CGPoint(x: 0, y: yBase - amp1 - amp2), end: CGPoint(x: 0, y: H), options: [])
        ctx.restoreGState()
    }

    drawWave(yBase: 266, amp1: 18, amp2: 9, phase: 0.4, topC: col(32, 54, 98, 0.34), botC: col(16, 26, 48, 0.42))
    drawWave(yBase: 304, amp1: 15, amp2: 7, phase: 2.1, topC: col(42, 82, 152, 0.28), botC: col(14, 22, 40, 0.55))
    drawWave(yBase: 342, amp1: 12, amp2: 5, phase: 3.9, topC: col(52, 112, 206, 0.22), botC: col(10, 16, 30, 0.65))

    // 6. Crisp sleek arrow centered at (330, 175) pointing from mCut.app -> Applications
    let ay: CGFloat = 175.0
    let x0: CGFloat = 290.0
    let x1: CGFloat = 370.0

    // Soft blue glow behind arrow
    ctx.saveGState()
    ctx.setShadow(offset: .zero, blur: 10, color: col(80, 165, 255, 0.55))
    ctx.setStrokeColor(col(236, 244, 255, 0.94))
    ctx.setLineWidth(3.6)
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)
    ctx.move(to: CGPoint(x: x0, y: ay))
    ctx.addLine(to: CGPoint(x: x1, y: ay))
    ctx.move(to: CGPoint(x: x1 - 15, y: ay - 13))
    ctx.addLine(to: CGPoint(x: x1, y: ay))
    ctx.addLine(to: CGPoint(x: x1 - 15, y: ay + 13))
    ctx.strokePath()
    ctx.restoreGState()

    // 8. Clean bottom caption ("Drag mCut to Applications to install")
    // Un-flip briefly for NSAttributedString drawing
    ctx.saveGState()
    ctx.translateBy(x: 0, y: H)
    ctx.scaleBy(x: 1, y: -1)
    let para = NSMutableParagraphStyle()
    para.alignment = .center
    let attrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 12.5, weight: .medium),
        .foregroundColor: NSColor(calibratedRed: 0.72, green: 0.80, blue: 0.93, alpha: 0.78),
        .paragraphStyle: para,
    ]
    let caption = NSAttributedString(string: "Drag mCut to Applications to install", attributes: attrs)
    caption.draw(in: NSRect(x: 0, y: 24, width: W, height: 22))
    ctx.restoreGState()

    NSGraphicsContext.restoreGraphicsState()

    // Set explicit 72 DPI for 1x or 144 DPI for 2x so Finder scales cleanly
    let png = rep.representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: path))
}

let fm = FileManager.default
try? fm.createDirectory(atPath: outDir, withIntermediateDirectories: true)
render(width: 660, height: 400, scale: 1.0, to: "\(outDir)/dmg-bg.png")
render(width: 1320, height: 800, scale: 2.0, to: "\(outDir)/dmg-bg@2x.png")
print("Generated \(outDir)/dmg-bg.png and \(outDir)/dmg-bg@2x.png")
