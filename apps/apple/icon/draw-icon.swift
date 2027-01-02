#!/usr/bin/env swift
// Draws the app icons: the gradient of the web console's logo (console.css)
// and a disc seen in a mirror, one half solid and the other its reflection.
//
//   swift apps/apple/icon/draw-icon.swift
//
// writes the iPhone and iPad icon (light, dark, tinted) into the asset catalog
// and AppIcon.icns for the Mac. Commit what it writes.
import AppKit

let apple = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let accent: [CGFloat] = [0x2F, 0x6F, 0xDE], violet: [CGFloat] = [0x6C, 0x5C, 0xE7]
let rgb = CGColorSpace(name: CGColorSpace.sRGB)!

func color(_ c: [CGFloat], _ alpha: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: rgb, components: c.map { $0 / 255 } + [alpha])!
}

/// From the top left to the bottom right. CGGradient would add noise against
/// banding, which makes the PNG twenty times as large.
func gradient(_ from: [CGFloat], _ to: [CGFloat], size: Int) -> CGImage {
    var pixels = [UInt8](repeating: 255, count: size * size * 4)
    for y in 0..<size {
        for x in 0..<size {
            let t = CGFloat(x + y) / CGFloat(2 * (size - 1))
            for i in 0..<3 { pixels[(y * size + x) * 4 + i] = UInt8((from[i] + (to[i] - from[i]) * t).rounded()) }
        }
    }
    return CGImage(width: size, height: size, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: size * 4, space: rgb,
                   bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                   provider: CGDataProvider(data: Data(pixels) as CFData)!, decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
}

enum Look { case light, dark, tinted, mac }

func draw(_ look: Look, size: Int) -> CGImage {
    let s = CGFloat(size)
    // An App Store icon must not have an alpha channel; the Mac's needs one.
    let alpha: CGImageAlphaInfo = look == .mac ? .premultipliedLast : .noneSkipLast
    let g = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: rgb, bitmapInfo: alpha.rawValue)!

    // iOS cuts the corners itself. A Mac icon brings its own shape and margin.
    let plate = look == .mac ? CGRect(x: 0, y: 0, width: s, height: s).insetBy(dx: s * 100 / 1024, dy: s * 100 / 1024)
        : CGRect(x: 0, y: 0, width: s, height: s)
    if look == .mac {
        g.addPath(CGPath(roundedRect: plate, cornerWidth: plate.width * 0.225, cornerHeight: plate.width * 0.225, transform: nil))
        g.clip()
    }

    let white: [CGFloat] = [255, 255, 255], black: [CGFloat] = [0, 0, 0]
    let ground: ([CGFloat], [CGFloat]), figure: (CGColor, CGColor)
    switch look {
    case .light, .mac: ground = (accent, violet); figure = (color(white), color(white, 0.45))
    case .dark: ground = ([0x19, 0x1D, 0x22], [0x11, 0x14, 0x18]); figure = (color([0x6E, 0xA0, 0xFF]), color([0xA2, 0x9B, 0xFE], 0.55))
    case .tinted: ground = (black, black); figure = (color(white), color(white, 0.5))
    }
    g.draw(gradient(ground.0, ground.1, size: Int(plate.width)), in: plate)

    let r = plate.width * 0.28, gap = plate.width * 0.05, c = CGPoint(x: plate.midX, y: plate.midY)
    for (side, fill) in [(CGFloat(-1), figure.0), (1, figure.1)] {
        g.setFillColor(fill)
        g.addArc(center: CGPoint(x: c.x + side * gap / 2, y: c.y), radius: r, startAngle: .pi / 2, endAngle: -.pi / 2, clockwise: side > 0)
        g.closePath()
        g.fillPath()
    }
    return g.makeImage()!
}

func write(_ image: CGImage, to url: URL) throws {
    try NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])!.write(to: url)
}

let ios = apple.appendingPathComponent("ios/MirrorSelf/Assets.xcassets/AppIcon.appiconset")
try write(draw(.light, size: 1024), to: ios.appendingPathComponent("icon.png"))
try write(draw(.dark, size: 1024), to: ios.appendingPathComponent("icon-dark.png"))
try write(draw(.tinted, size: 1024), to: ios.appendingPathComponent("icon-tinted.png"))

let set = FileManager.default.temporaryDirectory.appendingPathComponent("mirrorself-\(UUID().uuidString).iconset")
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: set) }
for points in [16, 32, 128, 256, 512] {
    try write(draw(.mac, size: points), to: set.appendingPathComponent("icon_\(points)x\(points).png"))
    try write(draw(.mac, size: points * 2), to: set.appendingPathComponent("icon_\(points)x\(points)@2x.png"))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", set.path, "-o", apple.appendingPathComponent("macos/Resources/AppIcon.icns").path]
try iconutil.run()
iconutil.waitUntilExit()
guard iconutil.terminationStatus == 0 else { fatalError("iconutil failed") }
print("Wrote the icons")
