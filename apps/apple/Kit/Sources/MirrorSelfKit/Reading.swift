import Foundation

/// Turning records into the words the sections show. Kept apart from the
/// views so that it can be tested.

public enum Snippet {
    public struct Part: Equatable, Sendable {
        public let text: String
        public let isMatch: Bool
    }

    /// Text from a document arrives as `{notice, content}`, between
    /// delimiters meant for agents.
    static func plain(_ v: JSON) -> String {
        guard case .object = v else { return v.string ?? "" }
        return (v["content"].string ?? "")
            .replacingOccurrences(of: #"</?untrusted-document-text>\n?"#, with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Matches arrive in [brackets].
    public static func parts(_ v: JSON) -> [Part] {
        var out: [Part] = []
        var rest = Substring(plain(v))
        func add(_ s: Substring, _ isMatch: Bool) { if !s.isEmpty { out.append(Part(text: String(s), isMatch: isMatch)) } }
        while let open = rest.firstIndex(of: "["), let close = rest[open...].firstIndex(of: "]") {
            add(rest[..<open], false)
            add(rest[rest.index(after: open)..<close], true)
            rest = rest[rest.index(after: close)...]
        }
        add(rest, false)
        return out
    }
}

public struct Detail: Identifiable, Equatable, Sendable {
    public let name: String
    public let value: String
    public var id: String { name }

    public init(name: String, value: String) {
        self.name = name
        self.value = value
    }
}

public enum Timeline {
    private static let hidden: Set<String> = ["observation_ids", "record_ids", "event_id", "fetched_at", "recurring_event_id", "raw_id"]
    private static let labels = ["sleep": "Sleep", "workout": "Workout", "meeting": "Meeting", "transaction": "Payment",
                                 "metric_deviation": "Notable", "checkup": "Checkup", "imaging_study": "Imaging",
                                 "photo": "Photo", "document": "Document"]
    /// A day, not a moment: their start is midnight UTC or the night's.
    private static let dateOnly: Set<String> = ["sleep", "checkup", "imaging_study", "metric_deviation"]

    public static func typeLabel(_ type: String) -> String { labels[type] ?? Fmt.label(type) }

    public static func time(_ event: JSON) -> String {
        dateOnly.contains(event["type"].string ?? "") ? "" : Fmt.time(event["start"].string)
    }

    public static func details(_ event: JSON) -> [Detail] {
        event["data"].object.sorted { $0.key < $1.key }.compactMap { key, v in
            guard !hidden.contains(key), let text = text(v), !text.isEmpty else { return nil }
            return Detail(name: Fmt.label(key), value: text)
        }
    }

    private static func text(_ v: JSON) -> String? {
        switch v {
        case .null: nil
        case .array(let a): a.compactMap { text($0) }.filter { !$0.isEmpty }.joined(separator: ", ")
        case .object(let o):
            v["name"].string ?? v["display_name"].string
                ?? o.sorted { $0.key < $1.key }.compactMap { k, x in text(x).map { "\(Fmt.label(k).lowercased()) \($0)" } }.joined(separator: ", ")
        case .number(let n): Fmt.number(n)
        default: v.string
        }
    }
}

public enum Labs {
    /// One printed value of an analyte on one date.
    public struct Point: Identifiable, Equatable, Sendable {
        public let id: Int
        public let date: String
        public let value: String
        public let flag: String?
        public let range: String?
        public let panel: String
        public let provider: String
    }

    public struct Analyte: Identifiable, Hashable, Sendable {
        public static func == (a: Self, b: Self) -> Bool { a.id == b.id && a.points == b.points }
        public func hash(into h: inout Hasher) { h.combine(id) }

        public let id: String
        public let name: String
        /// The Chinese name and the code.
        public let detail: String
        public let unitsDiffer: Bool
        /// By date, oldest first.
        public let points: [Point]

        public func on(_ date: String) -> [Point] { points.filter { $0.date == date } }
    }

    /// `labs/compare`, with the panel and the printed name that only the
    /// records in `labs` have.
    public static func analytes(compare: JSON, labs: JSON) -> [Analyte] {
        let record = labs["results"].keyed(by: "id")
        func printed(_ p: JSON, _ key: String) -> String {
            var seen: [String] = []
            for id in p["record_ids"].strings {
                if let s = record[id]?[key].string, !s.isEmpty, !seen.contains(s) { seen.append(s) }
            }
            return seen.joined(separator: " / ")
        }
        return compare["analytes"].array.enumerated().map { i, a in
            let points = a["points"].array.enumerated().map { j, p in
                Point(id: j, date: p["date"].string ?? "", value: Fmt.lab(p), flag: p["flag_as_printed"].string,
                      range: p["ref_text_as_printed"].string, panel: printed(p, "panel_as_printed"), provider: p["provider"].string ?? "–")
            }
            let order = points.enumerated().sorted { ($0.element.date, $0.offset) < ($1.element.date, $1.offset) }.map(\.element)
            return Analyte(id: "\(i) \(a["code"].string ?? "")",
                           name: a["display"].string ?? printed(a["points"][0], "analyte_name_as_printed"),
                           detail: [a["display_zh"].string, a["code"].string].compactMap { $0 }.joined(separator: " · "),
                           unitsDiffer: a["units_differ"].bool == true, points: order)
        }
    }

    public static func documentKind(_ d: JSON) -> String {
        switch d["doc_type"].string {
        case "checkup_report": "Checkup report"
        case "imaging_study": "Imaging study"
        case let other: Fmt.label(other ?? "document")
        }
    }

    /// What was recognised about a document, in the document's own words.
    public static func documentDetails(_ document: JSON) -> [String] {
        let d = document["details"], study = d["study"]
        let blank = d["rows_without_value"].array.count
        return [
            ["facility", "device_maker", "device_model", "time"].compactMap { study[$0].string }.filter { !$0.isEmpty }.joined(separator: " · "),
            d["panels"].strings.joined(separator: " · "),
            blank > 0 ? "\(Fmt.count(blank, "row")) listed without a value" : "",
            d["recognised_by"].string == "content" ? "Uploaded as a file, recognised by its content" : "",
        ].filter { !$0.isEmpty }
    }

    public static func subtitle(labs: JSON, reports: [JSON]) -> String {
        let imaging = reports.filter { $0["doc_type"].string == "imaging_study" }.count
        let pending = labs["pending_review"].int ?? 0
        return "\(labs["count"].string ?? "0") values from \(Fmt.count(reports.count - imaging, "checkup report"))"
            + (imaging > 0 ? " and \(Fmt.count(imaging, "imaging study", "imaging studies"))" : "")
            + (pending > 0 ? ", plus \(pending) waiting for review" : "") + "."
    }

    private static let reasons = [
        "low_confidence": "Low reading confidence",
        "unit_mismatch": "Unit doesn’t fit this analyte",
        "implausible_value": "Value outside the plausible range",
        "flag_range_disagree": "Printed flag disagrees with printed range",
        "unmapped_analyte": "No code for this name",
        "value_unreadable": "Value could not be read",
        "report_date_missing": "No report date found",
    ]

    public static func reason(_ code: String) -> String { reasons[code] ?? Fmt.label(code) }

    /// A correction to send. Nil if what was typed is not a number; an empty
    /// value leaves the value alone.
    public static func edit(value: String, unit: String, locale: Locale = .current) -> [String: any Sendable]? {
        var body: [String: any Sendable] = ["action": "edit"]
        if !value.trimmingCharacters(in: .whitespaces).isEmpty {
            guard let v = Fmt.typedNumber(value, locale: locale) else { return nil }
            body["value"] = v
        }
        let unit = unit.trimmingCharacters(in: .whitespaces)
        if !unit.isEmpty { body["unit"] = unit }
        return body
    }
}
