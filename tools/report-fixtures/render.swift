// Renders synthetic checkup-report specs (fixtures/reports/**/*.json) into the
// files the tests import: a PDF with a text layer, a scanned (image-only) PDF,
// phone-style photos of each page, phone screenshots (a clinic app's result
// page per spec page, or an imaging viewer), and a long screenshot (every
// page stitched into one tall image). A spec with `screen` is a screenshot of
// something that is no report (fixtures/reports/other). Fake data only; see
// regenerate.sh.
//
//   swiftc -O tools/report-fixtures/render.swift -o /tmp/render-reports
//   /tmp/render-reports fixtures/reports/acceptance/zh-checkup-2024.json ...

import CoreGraphics
import CoreImage
import CoreText
import Foundation
import ImageIO
import UniformTypeIdentifiers

struct Column: Decodable { let key: String; let label: String; let x: Double }
struct Row: Decodable {
    let name: String
    let abbr: String?
    let value: String
    let flag: String?
    let unit: String?
    let range: String?
}
struct Section: Decodable { let title: String; let rows: [Row] }
/// A table that sets this visit's results beside the last visit's. Its rows
/// repeat what the sections show, so they carry no ground truth.
struct CompareRow: Decodable {
    let category: String?
    let name: String
    let previous: String
    let previousRange: String
    let value: String
    let range: String
    let unit: String
    let trend: String?
}
struct Compare: Decodable {
    let title: String
    /// `上次（2024-03-05）` and `本次（2025-03-11）`.
    let previous: String
    let current: String
    /// Category, item, unit, trend, result, reference.
    let labels: [String]
    let rows: [CompareRow]
}
struct PageSpec: Decodable { let sections: [Section]; let notes: [String]?; let compare: Compare? }
struct Photo: Decodable { let angle: Double; let blur: Double; let noise: Double; let perspective: Double? }
/// The overlay of an imaging viewer: text in each corner of the image.
struct Viewer: Decodable {
    let app: String
    let topLeft: [String]
    let topRight: [String]
    let bottomLeft: [String]
    let bottomRight: [String]
    let thumbnail: String
}
/// One line of text on a screen that is no report: an order, a ticket.
struct ScreenLine: Decodable {
    let text: String
    let x: Double
    let top: Double
    let size: Double
    let right: Bool?
    let bold: Bool?
}
struct Spec: Decodable {
    let id: String
    let language: String
    let provider: String
    let title: String
    let header: [String]
    let columns: [Column]
    let pages: [PageSpec]
    let outputs: [String]
    let photo: Photo?
    /// Screenshots: the status-bar clock, a link drawn right of the panel
    /// title, and the viewer overlay (instead of result cards).
    let clock: String?
    let link: String?
    let viewer: Viewer?
    let screen: [ScreenLine]?
}

let pageW: CGFloat = 595, pageH: CGFloat = 842

func font(_ spec: Spec, size: CGFloat, bold: Bool = false) -> CTFont {
    let names = spec.language == "zh"
        ? (bold ? ["PingFangSC-Semibold", "STHeitiSC-Medium"] : ["PingFangSC-Regular", "STHeitiSC-Light"])
        : (bold ? ["Helvetica-Bold"] : ["Helvetica"])
    for n in names {
        let f = CTFontCreateWithName(n as CFString, size, nil)
        if (CTFontCopyPostScriptName(f) as String) == n { return f }
    }
    return CTFontCreateWithName(names[0] as CFString, size, nil)
}

/// Draws `text` with its top-left corner at (x, top) in top-left page coordinates.
func draw(_ ctx: CGContext, _ text: String, x: CGFloat, top: CGFloat, font f: CTFont, center: Bool = false) {
    let attrs: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): f,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(gray: 0.05, alpha: 1),
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs))
    let width = CTLineGetTypographicBounds(line, nil, nil, nil)
    let ascent = CTFontGetAscent(f)
    ctx.textPosition = CGPoint(x: center ? x - CGFloat(width) / 2 : x, y: pageH - top - ascent)
    CTLineDraw(line, ctx)
}

func cell(_ row: Row, _ key: String) -> String {
    switch key {
    case "name": return row.name
    case "abbr": return row.abbr ?? ""
    case "value": return row.value
    case "value_flag": return row.value + (row.flag ?? "")
    case "flag": return row.flag ?? ""
    case "unit": return row.unit ?? ""
    case "range": return row.range ?? ""
    default: return ""
    }
}

func drawPage(_ ctx: CGContext, _ spec: Spec, _ index: Int) {
    ctx.setFillColor(CGColor(gray: 1, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: pageW, height: pageH))
    let zh = spec.language == "zh"
    var y: CGFloat = 40
    draw(ctx, spec.provider, x: pageW / 2, top: y, font: font(spec, size: 16, bold: true), center: true)
    y += 24
    draw(ctx, spec.title, x: pageW / 2, top: y, font: font(spec, size: 13, bold: true), center: true)
    y += 26
    for (i, h) in spec.header.enumerated() {
        draw(ctx, h, x: 50 + CGFloat(i % 2) * 260, top: y, font: font(spec, size: 9.5))
        if i % 2 == 1 { y += 15 }
    }
    if spec.header.count % 2 == 1 { y += 15 }
    y += 6
    ctx.setStrokeColor(CGColor(gray: 0.3, alpha: 1))
    ctx.setLineWidth(0.8)
    ctx.stroke(CGRect(x: 45, y: pageH - y, width: pageW - 90, height: 0.1))
    y += 10

    let page = spec.pages[index]
    for section in page.sections {
        draw(ctx, section.title, x: 50, top: y, font: font(spec, size: 11, bold: true))
        y += 18
        for c in spec.columns {
            draw(ctx, c.label, x: c.x, top: y, font: font(spec, size: 9.5, bold: true))
        }
        y += 15
        for row in section.rows {
            for c in spec.columns {
                let text = cell(row, c.key)
                if !text.isEmpty { draw(ctx, text, x: c.x, top: y, font: font(spec, size: 9.5)) }
            }
            y += 15.5
        }
        y += 10
    }
    if let c = page.compare {
        drawCompare(ctx, spec, c, top: &y)
    }
    for note in page.notes ?? [] {
        draw(ctx, note, x: 50, top: y, font: font(spec, size: 8.5))
        y += 13
    }
    let footer = zh ? "第 \(index + 1) 页 / 共 \(spec.pages.count) 页" : "Page \(index + 1) of \(spec.pages.count)"
    draw(ctx, footer, x: pageW / 2, top: pageH - 40, font: font(spec, size: 8.5), center: true)
}

/// The comparison table: one pair of result and reference columns per visit,
/// and a category column whose text wraps two characters a line beside the
/// rows it covers (between them, or level with one).
func drawCompare(_ ctx: CGContext, _ spec: Spec, _ c: Compare, top y: inout CGFloat) {
    let plain = font(spec, size: 8.5), bold = font(spec, size: 8.5, bold: true)
    draw(ctx, c.title, x: pageW / 2, top: y, font: font(spec, size: 11, bold: true), center: true)
    y += 26
    draw(ctx, c.previous, x: 265, top: y, font: bold, center: true)
    draw(ctx, c.current, x: 390, top: y, font: bold, center: true)
    y += 13
    for (label, x) in zip(c.labels.prefix(4), [54, 133, 471, 520] as [CGFloat]) {
        draw(ctx, label, x: x, top: y, font: bold)
    }
    y += 13
    for x in [223, 346] as [CGFloat] {
        draw(ctx, c.labels[4], x: x, top: y, font: bold)
        draw(ctx, c.labels[5], x: x + 53, top: y, font: bold)
    }
    y += 24
    let step: CGFloat = 22
    var i = 0
    while i < c.rows.count {
        var j = i
        while j < c.rows.count && c.rows[j].category == c.rows[i].category { j += 1 }
        let first = y
        for row in c.rows[i..<j] {
            let cells: [(String, CGFloat)] = [
                (row.name, 86), (row.previous, 222), (row.previousRange, 276), (row.value, 346), (row.range, 401), (row.unit, 466),
                (row.trend ?? "", 524),
            ]
            for (text, x) in cells where !text.isEmpty {
                draw(ctx, text, x: x, top: y, font: plain)
            }
            y += step
        }
        if let category = c.rows[i].category {
            let chars = Array(category)
            let pieces = stride(from: 0, to: chars.count, by: 2).map { String(chars[$0..<min($0 + 2, chars.count)]) }
            var pieceTop = (first + y - step) / 2 - CGFloat(pieces.count - 1) * 7
            for piece in pieces {
                draw(ctx, piece, x: 52, top: pieceTop, font: plain)
                pieceTop += 14
            }
        }
        i = j
    }
    y += 10
}

func bitmap(_ spec: Spec, _ index: Int, scale: CGFloat) -> CGImage {
    let ctx = CGContext(data: nil, width: Int(pageW * scale), height: Int(pageH * scale), bitsPerComponent: 8,
                        bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    ctx.scaleBy(x: scale, y: scale)
    drawPage(ctx, spec, index)
    return ctx.makeImage()!
}

func writePDF(_ url: URL, pages: Int, _ body: (CGContext, Int) -> Void) {
    var box = CGRect(x: 0, y: 0, width: pageW, height: pageH)
    let info: [CFString: Any] = [kCGPDFContextCreator: "MirrorSelf synthetic fixture", kCGPDFContextTitle: url.lastPathComponent]
    let ctx = CGContext(url as CFURL, mediaBox: &box, info as CFDictionary)!
    for i in 0..<pages {
        ctx.beginPDFPage(nil)
        body(ctx, i)
        ctx.endPDFPage()
    }
    ctx.closePDF()
}

let ci = CIContext(options: [.useSoftwareRenderer: true])

/// Grain, blur, rotation and a desk background: a phone photo of a printout.
func photograph(_ page: CGImage, _ p: Photo, seed: Int) -> CGImage {
    var img = CIImage(cgImage: page)
    let extent = img.extent
    // Paper tint and uneven light.
    img = img.applyingFilter("CIColorMatrix", parameters: [
        "inputRVector": CIVector(x: 0.96, y: 0, z: 0, w: 0),
        "inputGVector": CIVector(x: 0, y: 0.94, z: 0, w: 0),
        "inputBVector": CIVector(x: 0, y: 0, z: 0.88, w: 0),
    ])
    let light = CIFilter(name: "CIRadialGradient", parameters: [
        "inputCenter": CIVector(x: extent.width * 0.35, y: extent.height * 0.7),
        "inputRadius0": extent.width * 0.2, "inputRadius1": extent.width * 1.1,
        "inputColor0": CIColor(red: 1, green: 1, blue: 1, alpha: 0),
        "inputColor1": CIColor(red: 0, green: 0, blue: 0, alpha: 0.22),
    ])!.outputImage!.cropped(to: extent)
    img = light.composited(over: img)
    if p.noise > 0 {
        let noise = CIFilter(name: "CIRandomGenerator")!.outputImage!
            .transformed(by: CGAffineTransform(translationX: CGFloat(seed * 37), y: CGFloat(seed * 11)))
            .cropped(to: extent)
            .applyingFilter("CIColorMatrix", parameters: [
                "inputRVector": CIVector(x: 1, y: 0, z: 0, w: 0), "inputGVector": CIVector(x: 1, y: 0, z: 0, w: 0),
                "inputBVector": CIVector(x: 1, y: 0, z: 0, w: 0),
                "inputAVector": CIVector(x: 0, y: 0, z: 0, w: CGFloat(p.noise)),
                "inputBiasVector": CIVector(x: -0.5, y: -0.5, z: -0.5, w: 0),
            ])
        img = noise.applyingFilter("CIAdditionCompositing", parameters: [kCIInputBackgroundImageKey: img]).cropped(to: extent)
    }
    if p.blur > 0 {
        img = img.clampedToExtent().applyingGaussianBlur(sigma: p.blur).cropped(to: extent)
    }
    if let k = p.perspective, k > 0 {
        let w = extent.width, h = extent.height
        img = img.applyingFilter("CIPerspectiveTransform", parameters: [
            "inputTopLeft": CIVector(x: w * k, y: h), "inputTopRight": CIVector(x: w * (1 - k * 0.4), y: h * (1 - k * 0.3)),
            "inputBottomLeft": CIVector(x: 0, y: 0), "inputBottomRight": CIVector(x: w, y: h * k * 0.2),
        ])
    }
    let angle = CGFloat(p.angle) * .pi / 180
    img = img.transformed(by: CGAffineTransform(rotationAngle: angle))
    let margin: CGFloat = 70
    let canvas = img.extent.insetBy(dx: -margin, dy: -margin)
    let desk = CIImage(color: CIColor(red: 0.36, green: 0.33, blue: 0.30)).cropped(to: canvas)
    img = img.composited(over: desk)
    return ci.createCGImage(img, from: canvas)!
}

// MARK: Screenshots

let shotW: CGFloat = 1060, shotH: CGFloat = 2376

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) -> CGColor { CGColor(red: r, green: g, blue: b, alpha: 1) }

func screenFont(_ size: CGFloat, bold: Bool = false) -> CTFont {
    CTFontCreateWithName((bold ? "PingFangSC-Semibold" : "PingFangSC-Regular") as CFString, size, nil)
}

func textWidth(_ text: String, _ f: CTFont) -> CGFloat {
    let attrs = [NSAttributedString.Key(kCTFontAttributeName as String): f]
    return CGFloat(CTLineGetTypographicBounds(CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs)), nil, nil, nil))
}

enum Align { case left, center, right }

/// Draws `text` at (x, top) in pixels from the top left of a screenshot.
func put(_ ctx: CGContext, _ text: String, x: CGFloat, top: CGFloat, _ f: CTFont, _ color: CGColor, _ align: Align = .left) {
    let attrs: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): f,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs))
    let width = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
    let left: CGFloat
    switch align {
    case .left: left = x
    case .center: left = x - width / 2
    case .right: left = x - width
    }
    ctx.textPosition = CGPoint(x: left, y: shotH - top - CTFontGetAscent(f))
    CTLineDraw(line, ctx)
}

func box(_ ctx: CGContext, x: CGFloat, top: CGFloat, w: CGFloat, h: CGFloat, radius: CGFloat, _ color: CGColor) {
    ctx.setFillColor(color)
    ctx.addPath(CGPath(roundedRect: CGRect(x: x, y: shotH - top - h, width: w, height: h), cornerWidth: radius, cornerHeight: radius, transform: nil))
    ctx.fillPath()
}

/// Breaks `text` to fit `width`: between Chinese characters anywhere, in
/// Latin text only at spaces, as a phone's text view does.
func wrap(_ text: String, _ f: CTFont, width: CGFloat) -> [String] {
    var pieces: [String] = []
    var word = ""
    for ch in text {
        if ch.isASCII && ch != " " {
            word.append(ch)
        } else {
            if !word.isEmpty { pieces.append(word); word = "" }
            pieces.append(String(ch))
        }
    }
    if !word.isEmpty { pieces.append(word) }
    var lines: [String] = []
    var line = ""
    for piece in pieces {
        if !line.isEmpty && textWidth(line + piece, f) > width {
            lines.append(line.trimmingCharacters(in: .whitespaces))
            line = piece == " " ? "" : piece
        } else {
            line += piece
        }
    }
    if !line.trimmingCharacters(in: .whitespaces).isEmpty { lines.append(line.trimmingCharacters(in: .whitespaces)) }
    return lines
}

func screen() -> CGContext {
    let ctx = CGContext(data: nil, width: Int(shotW), height: Int(shotH), bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    ctx.setFillColor(rgb(1, 1, 1))
    ctx.fill(CGRect(x: 0, y: 0, width: shotW, height: shotH))
    return ctx
}

func statusBar(_ ctx: CGContext, _ spec: Spec, _ color: CGColor) {
    put(ctx, spec.clock ?? "20:14", x: 80, top: 36, screenFont(40, bold: true), color)
    put(ctx, "5G", x: 830, top: 40, screenFont(30, bold: true), color)
    box(ctx, x: 906, top: 40, w: 70, h: 36, radius: 10, color)
    box(ctx, x: 354, top: 2338, w: 352, h: 10, radius: 5, rgb(0.6, 0.6, 0.6))
}

/// A clinic app's "report details" page: one panel, a card per analyte with
/// the reference range before the value and the unit attached to both.
func drawAppPage(_ spec: Spec, _ index: Int) -> CGImage {
    let ctx = screen()
    box(ctx, x: 0, top: 0, w: shotW, h: 470, radius: 0, rgb(0.85, 0.84, 0.97))
    box(ctx, x: 0, top: 428, w: shotW, h: shotH - 428 - 70, radius: 48, rgb(1, 1, 1))
    box(ctx, x: 0, top: 2310, w: shotW, h: 66, radius: 0, rgb(0.96, 0.96, 0.96))
    let ink = rgb(0.12, 0.12, 0.14), gray = rgb(0.5, 0.5, 0.52)
    statusBar(ctx, spec, ink)
    put(ctx, spec.title, x: shotW / 2, top: 140, screenFont(48), ink, .center)
    if spec.header.count >= 2 {
        put(ctx, spec.header[0], x: 205, top: 272, screenFont(34), gray)
        put(ctx, spec.header[1], x: 205, top: 328, screenFont(38), ink)
    }
    let section = spec.pages[index].sections[0]
    put(ctx, section.title, x: 56, top: 494, screenFont(40), ink)
    if let link = spec.link {
        put(ctx, link, x: 1006, top: 498, screenFont(34), rgb(0.33, 0.33, 0.72), .right)
    }
    let centers: [CGFloat] = [238, 530, 820]
    for (i, c) in spec.columns.prefix(3).enumerated() {
        put(ctx, c.label, x: centers[i], top: 592, screenFont(40), gray, .center)
    }
    let body = screenFont(34)
    var top: CGFloat = 695
    for row in section.rows {
        let unit = row.unit ?? ""
        let range = (row.range ?? "").isEmpty ? "-" : row.range!
        let reference = unit.isEmpty ? range : "\(range) \(unit)"
        var value = row.value + unit
        if let f = row.flag { value += " " + f }
        let squeezedName = textWidth(value, body) > 330
        let cells = [wrap(row.name, body, width: squeezedName ? 250 : 290), wrap(reference, body, width: 300), [value]]
        // A long value takes room from the other columns, as a flex row does.
        let squeezed = squeezedName
        let at: [CGFloat] = squeezed ? [215, 458, 778] : centers
        let high = row.flag == "↑", low = row.flag == "↓"
        box(ctx, x: 58, top: top, w: 944, h: 110, radius: 22, high ? rgb(0.97, 0.9, 0.92) : low ? rgb(0.9, 0.94, 0.98) : rgb(0.955, 0.955, 0.955))
        for (i, lines) in cells.enumerated() {
            let color = i == 2 && high ? rgb(0.8, 0.15, 0.2) : i == 2 && low ? rgb(0.2, 0.55, 0.9) : ink
            let first = top + 55 - CGFloat(lines.count) * 26
            for (k, line) in lines.enumerated() {
                put(ctx, line, x: at[i], top: first + CGFloat(k) * 52 + 3, body, color, .center)
            }
        }
        top += 132
    }
    // The date of the results, next to a small calendar glyph.
    ctx.setStrokeColor(gray)
    ctx.setLineWidth(4)
    ctx.stroke(CGRect(x: 392, y: shotH - (top + 22) - 36, width: 34, height: 36))
    put(ctx, spec.pages[index].notes?.first ?? "", x: 452, top: top + 14, screenFont(40), gray)
    return ctx.makeImage()!
}

/// An imaging viewer in a phone's browser: a dark image with the study's
/// details overlaid in its corners. The "image" is a few grey shapes.
func drawViewer(_ spec: Spec, _ v: Viewer) -> CGImage {
    let ctx = screen()
    let ink = rgb(0.1, 0.1, 0.1), pale = rgb(0.86, 0.86, 0.86)
    statusBar(ctx, spec, ink)
    put(ctx, v.app, x: shotW / 2, top: 140, screenFont(50), ink, .center)
    box(ctx, x: 0, top: 232, w: shotW, h: 240, radius: 0, rgb(0.28, 0.28, 0.28))
    put(ctx, "主菜单", x: 42, top: 256, screenFont(42, bold: true), pale)
    box(ctx, x: 0, top: 472, w: shotW, h: 1838, radius: 0, rgb(0, 0, 0))
    box(ctx, x: 8, top: 726, w: 1044, h: 1120, radius: 0, rgb(0.22, 0.22, 0.22))
    ctx.setFillColor(rgb(0.1, 0.1, 0.1))
    ctx.fillEllipse(in: CGRect(x: 150, y: shotH - 1500, width: 330, height: 620))
    ctx.fillEllipse(in: CGRect(x: 620, y: shotH - 1500, width: 300, height: 600))
    let f = screenFont(30)
    for (i, line) in v.topLeft.enumerated() { put(ctx, line, x: 8, top: 484 + CGFloat(i) * 48, f, pale) }
    for (i, line) in v.topRight.enumerated() { put(ctx, line, x: 1052, top: 484 + CGFloat(i) * 48, f, pale, .right) }
    let bottom = 2096 - CGFloat(max(v.bottomLeft.count, v.bottomRight.count)) * 48
    for (i, line) in v.bottomLeft.enumerated() { put(ctx, line, x: 8, top: bottom + CGFloat(i) * 48, f, pale) }
    for (i, line) in v.bottomRight.enumerated() { put(ctx, line, x: 1052, top: bottom + CGFloat(i) * 48, f, pale, .right) }
    box(ctx, x: 34, top: 2124, w: 526, h: 112, radius: 8, rgb(0.18, 0.18, 0.18))
    put(ctx, v.thumbnail, x: 176, top: 2152, screenFont(34), pale)
    return ctx.makeImage()!
}

/// Any other app's screen: the spec's lines where it puts them.
func drawScreen(_ spec: Spec, _ lines: [ScreenLine]) -> CGImage {
    let ctx = screen()
    let ink = rgb(0.12, 0.12, 0.14)
    statusBar(ctx, spec, ink)
    for l in lines {
        put(ctx, l.text, x: CGFloat(l.x), top: CGFloat(l.top), screenFont(CGFloat(l.size), bold: l.bold ?? false), ink, l.right == true ? .right : .left)
    }
    return ctx.makeImage()!
}

func writeJPEG(_ url: URL, _ image: CGImage, quality: Double) {
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.jpeg.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
    CGImageDestinationFinalize(dest)
}

func grayscale(_ image: CGImage) -> CGImage {
    let ctx = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)!
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
    return ctx.makeImage()!
}

for path in CommandLine.arguments.dropFirst() {
    let url = URL(fileURLWithPath: path)
    let spec = try JSONDecoder().decode(Spec.self, from: Data(contentsOf: url))
    let dir = url.deletingLastPathComponent()
    let n = spec.pages.count
    for output in spec.outputs {
        switch output {
        case "pdf":
            writePDF(dir.appendingPathComponent("\(spec.id).pdf"), pages: n) { ctx, i in drawPage(ctx, spec, i) }
        case "scan":
            writePDF(dir.appendingPathComponent("\(spec.id).scan.pdf"), pages: n) { ctx, i in
                ctx.draw(grayscale(bitmap(spec, i, scale: 2.2)), in: CGRect(x: 0, y: 0, width: pageW, height: pageH))
            }
        case "photo":
            let p = spec.photo ?? Photo(angle: 1.2, blur: 0.7, noise: 0.06, perspective: nil)
            for i in 0..<n {
                let shot = photograph(bitmap(spec, i, scale: 2.0), p, seed: i + spec.id.count)
                writeJPEG(dir.appendingPathComponent("\(spec.id).photo-p\(i + 1).jpg"), shot, quality: 0.72)
            }
        case "screenshot":
            if let v = spec.viewer {
                writeJPEG(dir.appendingPathComponent("\(spec.id).screenshot-p1.jpg"), drawViewer(spec, v), quality: 0.85)
            }
            if let lines = spec.screen {
                writeJPEG(dir.appendingPathComponent("\(spec.id).screenshot-p1.jpg"), drawScreen(spec, lines), quality: 0.6)
            }
            for i in 0..<n where spec.viewer == nil {
                writeJPEG(dir.appendingPathComponent("\(spec.id).screenshot-p\(i + 1).jpg"), drawAppPage(spec, i), quality: 0.85)
            }
        case "long":
            // What a phone's scrolling screenshot of the report gives: every
            // page in one image, about as wide as a phone screen.
            let pages = (0..<n).map { bitmap(spec, $0, scale: 1.8) }
            let w = pages[0].width, h = pages.reduce(0) { $0 + $1.height }
            let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
            var top = 0
            for page in pages {
                ctx.draw(page, in: CGRect(x: 0, y: h - top - page.height, width: w, height: page.height))
                top += page.height
            }
            writeJPEG(dir.appendingPathComponent("\(spec.id).long.jpg"), ctx.makeImage()!, quality: 0.8)
        default:
            FileHandle.standardError.write("unknown output \(output)\n".data(using: .utf8)!)
        }
    }
    print("rendered \(spec.id) (\(spec.outputs.joined(separator: ", ")))")
}
