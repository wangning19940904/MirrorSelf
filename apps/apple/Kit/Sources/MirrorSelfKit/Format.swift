import Foundation

/// Display formatting shared by every view (the web console uses the same rules).
public enum Fmt {
    static let unitLabels: [String: String] = [
        "/min": "bpm", "{steps}": "steps", "u[IU]/mL": "µIU/mL", "10*9/L": "×10⁹/L", "10*12/L": "×10¹²/L",
        "mL/min/{1.73_m2}": "mL/min/1.73m²", "{count}": "", "mL/(kg.min)": "mL/kg·min",
    ]

    public static func unit(_ u: String?) -> String {
        guard let u else { return "" }
        return unitLabels[u] ?? u
    }

    /// A number for reading at a glance: rounded, in the device's own notation.
    /// Never for lab values; see `exact` and `lab`.
    public static func number(_ v: Double?, digits: Int? = nil) -> String {
        guard let v, v.isFinite else { return "–" }
        let max = digits ?? (abs(v) >= 1000 ? 0 : abs(v) >= 100 ? 1 : 2)
        let style = FloatingPointFormatStyle<Double>.number.precision(.fractionLength(0...max))
        // What rounds to nothing has no sign: "0", not "-0".
        let text = v.formatted(style)
        return v < 0 && text == (-0.0).formatted(style) ? 0.0.formatted(style) : text
    }

    /// Every digit the API sent, with a point and no grouping: 1.015 and 1.02
    /// are different lab results, and "1,015" next to a printed range of
    /// "1.005-1.030" would be a third.
    public static func exact(_ v: Double) -> String {
        guard v.isFinite else { return "–" }
        // The shortest text that reads back as the same number, which is what
        // the API sent; Decimal only writes it without an exponent.
        let shortest = "\(v)"
        if !shortest.contains("e") { return shortest.hasSuffix(".0") ? String(shortest.dropLast(2)) : shortest }
        guard let plain = Decimal(string: shortest, locale: Locale(identifier: "en_US_POSIX")) else { return shortest }
        return "\(plain)"
    }

    /// A lab value as the report prints it ("4.20"), with its unit; the
    /// report's own words where it has no number. One without printed text,
    /// such as a value corrected in review, is `exact`.
    public static func lab(_ r: JSON) -> String {
        if case .number(let v) = r["value"] {
            let printed = r["value_as_printed"].string ?? ""
            let value = printed.isEmpty ? exact(v) : printed
            let u = unit(r["unit"].string)
            return u.isEmpty ? value : "\(value) \(u)"
        }
        guard let text = r["value_text"].string, !text.isEmpty else { return "–" }
        return text
    }

    /// A lab value somebody typed. Nil unless it can be read one way only: a
    /// comma is a decimal sign where the region says so and a mistake
    /// elsewhere, never something to skip ("5,1" must not become 51).
    public static func typedNumber(_ text: String, locale: Locale = .current) -> Double? {
        var s = text.trimmingCharacters(in: .whitespaces)
        if s.contains(","), !s.contains("."), locale.decimalSeparator == "," {
            s = s.replacingOccurrences(of: ",", with: ".")
        }
        guard s.range(of: #"^[-+]?[0-9]+(\.[0-9]+)?$"#, options: .regularExpression) != nil,
              let v = Double(s), v.isFinite else { return nil }
        return v
    }

    public static func duration(_ minutes: Double) -> String {
        guard let total = Int(exactly: minutes.rounded()) else { return "–" }
        let h = total / 60, m = total % 60
        return h > 0 ? String(format: "%dh %02dm", h, m) : "\(m) min"
    }

    /// A metric's value with its unit; minutes of 60 and over read as hours.
    public static func value(_ v: Double?, _ unit: String?) -> String {
        guard let v else { return "–" }
        if unit == "min", abs(v) >= 60 { return duration(v) }
        let u = Fmt.unit(unit)
        return u.isEmpty ? number(v) : "\(number(v)) \(u)"
    }

    public static func money(_ v: Double, _ currency: String?) -> String {
        let symbol = currency == "CNY" ? "¥" : currency.map { "\($0) " } ?? ""
        let body = abs(v).formatted(.number.precision(.fractionLength(2)))
        return "\(v < 0 ? "−" : "")\(symbol)\(body)"
    }

    private static let dayParser: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.calendar = Calendar(identifier: .gregorian)
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    public static func day(_ s: String?) -> Date? {
        guard let s, s.count >= 10 else { return nil }
        return dayParser.date(from: String(s.prefix(10)))
    }

    public static func date(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(date: .abbreviated, time: .omitted)
    }

    public static func shortDate(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(.dateTime.month(.abbreviated).day())
    }

    public static func longDay(_ s: String?) -> String {
        guard let d = day(s) else { return "–" }
        return d.formatted(.dateTime.weekday(.wide).year().month(.abbreviated).day())
    }

    public static func range(_ a: String?, _ b: String?) -> String {
        guard let a, let b else { return "–" }
        return a == b ? date(a) : "\(date(a)) – \(date(b))"
    }

    /// RFC 3339 timestamps, with or without fractional seconds.
    public static func instant(_ s: String?) -> Date? {
        guard var s else { return nil }
        if let dot = s.firstIndex(of: "."),
           let end = s[dot...].firstIndex(where: { $0 == "Z" || $0 == "+" || $0 == "-" }) {
            s.removeSubrange(dot..<end)
        }
        return try? Date.ISO8601FormatStyle().parse(s)
    }

    public static func time(_ s: String?) -> String {
        guard let d = instant(s) else { return "" }
        return d.formatted(date: .omitted, time: .shortened)
    }

    public static func stamp(_ s: String?) -> String {
        guard let d = instant(s) else { return s ?? "–" }
        return d.formatted(date: .abbreviated, time: .shortened)
    }

    public static func z(_ z: Double?) -> String {
        guard let z else { return "" }
        return "z \(z > 0 ? "+" : "")\(number(z, digits: 1))"
    }

    public static func label(_ s: String) -> String {
        let spaced = s.replacingOccurrences(of: "_", with: " ")
        return spaced.prefix(1).uppercased() + spaced.dropFirst()
    }

    /// "1 report", "2 reports".
    public static func count(_ n: Int, _ one: String, _ many: String? = nil) -> String {
        "\(n) \(n == 1 ? one : many ?? one + "s")"
    }
}
