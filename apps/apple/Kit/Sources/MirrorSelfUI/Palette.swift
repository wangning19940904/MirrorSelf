import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// The web console's colours (console.css), light and dark.
public enum Palette {
    public static let accent = Color(light: 0x2F6FDE, dark: 0x6EA0FF)
    static let good = Color(light: 0x1F8A5B, dark: 0x4CC38A)
    static let warn = Color(light: 0xB26A00, dark: 0xE2A23B)
    static let bad = Color(light: 0xC23B3B, dark: 0xF07272)
    static let sleep = Color(light: 0x6C5CE7, dark: 0xA29BFE)
    static let checkup = Color(light: 0x8E44AD, dark: 0xC39BD3)
    static let item = Color(light: 0x00838F, dark: 0x4DD0E1)
    static let baseline = Color(light: 0x8A93A0, dark: 0x7B8490)

    #if os(macOS)
    static let page = Color(nsColor: .windowBackgroundColor)
    static let panel = Color(nsColor: .textBackgroundColor)
    #else
    static let page = Color(uiColor: .systemGroupedBackground)
    static let panel = Color(uiColor: .secondarySystemGroupedBackground)
    #endif

    /// What kind of thing an event is, never how good it is.
    static func event(_ type: String) -> Color {
        switch type {
        case "sleep": sleep
        case "workout": good
        case "meeting": accent
        case "transaction": warn
        case "metric_deviation": bad
        case "checkup", "imaging_study": checkup
        default: item
        }
    }
}

private extension Color {
    init(light: UInt32, dark: UInt32) {
        #if os(macOS)
        self.init(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? NSColor(rgb: dark) : NSColor(rgb: light) })
        #else
        self.init(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(rgb: dark) : UIColor(rgb: light) })
        #endif
    }
}

#if os(macOS)
private extension NSColor {
    convenience init(rgb: UInt32) {
        self.init(srgbRed: CGFloat(rgb >> 16 & 0xFF) / 255, green: CGFloat(rgb >> 8 & 0xFF) / 255, blue: CGFloat(rgb & 0xFF) / 255, alpha: 1)
    }
}
#else
private extension UIColor {
    convenience init(rgb: UInt32) {
        self.init(red: CGFloat(rgb >> 16 & 0xFF) / 255, green: CGFloat(rgb >> 8 & 0xFF) / 255, blue: CGFloat(rgb & 0xFF) / 255, alpha: 1)
    }
}
#endif
