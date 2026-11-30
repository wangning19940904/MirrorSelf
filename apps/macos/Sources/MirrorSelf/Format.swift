import Foundation

/// Display formatting shared by every view (the web console uses the same rules).
enum Fmt {
    static let unitLabels: [String: String] = [
        "/min": "bpm", "{steps}": "steps", "u[IU]/mL": "µIU/mL", "10*9/L": "×10⁹/L", "10*12/L": "×10¹²/L",
        "mL/min/{1.73_m2}": "mL/min/1.73m²", "{count}": "", "mL/(kg.min)": "mL/kg·min",
    ]

    static func unit(_ u: String?) -> String {
        guard let u else { return "" }
        return unitLabels[u] ?? u
    }

    static func number(_ v: Double?, digits: Int? = nil) -> String {
        guard let v, v.isFinite else { return "–" }
        let max = digits ?? (abs(v) >= 1000 ? 0 : abs(v) >= 100 ? 1 : 2)
        return v.formatted(.number.precision(.fractionLength(0...max)))
    }

    static func duration(_ minutes: Double) -> String {
        let total = Int(minutes.rounded())
        let h = total / 60, m = total % 60
        return h > 0 ? String(format: "%dh %02dm", h, m) : "\(m) min"
    }

    /// A value with its unit; minutes of 60 and over read as hours.
    static func value(_ v: Double?, _ unit: String?) -> String {
        guard let v else { return "–" }
        if unit == "min", abs(v) >= 60 { return duration(v) }
        let u = Fmt.unit(unit)
        return u.isEmpty ? number(v) : "\(number(v)) \(u)"
    }

    static func money(_ v: Double, _ currency: String?) -> String {
        let symbol = currency == "CNY" || currency == nil ? "¥" : "\(currency!) "
        let body = abs(v).formatted(.number.precision(.fractionLength(2)))
        return "\(v < 0 ? "−" : "")\(symbol)\(body)"
    }

    private static let dayParser: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    static func day(_ s: String?) -> Date? {
        guard let s, s.count >= 10 else { return nil }
        return dayParser.date(from: String(s.prefix(10)))
    }

    static func date(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(date: .abbreviated, time: .omitted)
    }

    static func shortDate(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(.dateTime.month(.abbreviated).day())
    }

    static func longDay(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(.dateTime.weekday(.wide).year().month(.abbreviated).day())
    }

    static func range(_ a: String?, _ b: String?) -> String {
        guard let a, let b else { return "–" }
        return a == b ? date(a) : "\(date(a)) – \(date(b))"
    }

    private static let iso = ISO8601DateFormatter()

    /// RFC 3339 timestamps, with or without fractional seconds.
    static func instant(_ s: String?) -> Date? {
        guard var s else { return nil }
        if let dot = s.firstIndex(of: "."),
           let end = s[dot...].firstIndex(where: { $0 == "Z" || $0 == "+" || $0 == "-" }) {
            s.removeSubrange(dot..<end)
        }
        return iso.date(from: s)
    }

    static func time(_ s: String?) -> String {
        guard let d = instant(s) else { return "" }
        return d.formatted(date: .omitted, time: .shortened)
    }

    static func stamp(_ s: String?) -> String {
        guard let d = instant(s) else { return s ?? "–" }
        return d.formatted(date: .abbreviated, time: .shortened)
    }

    static func z(_ z: Double?) -> String {
        guard let z else { return "" }
        return "z \(z > 0 ? "+" : "")\(number(z, digits: 1))"
    }

    static func label(_ s: String) -> String {
        let spaced = s.replacingOccurrences(of: "_", with: " ")
        return spaced.prefix(1).uppercased() + spaced.dropFirst()
    }
}
