import MirrorSelfKit
import SwiftUI

struct OverviewView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow

    var body: some View {
        AsyncContent(load: {
            async let o = hub.get("overview")
            async let n = hub.get("timeline", query: ["types": "metric_deviation", "limit": "6"])
            return try await (o, n)
        }) { (o: JSON, notable: JSON) in
            Page("What this home holds, and the latest value of each key metric next to its own 28-day baseline.") {
                CardGrid {
                    ForEach(o["latest"].array, id: \.self) { m in
                        Button { hub.showMetric(m["code"].string ?? "") } label: {
                            StatCard(label: m["display"].string ?? "",
                                     value: Fmt.value(m["value"].double, m["unit"].string),
                                     meta: latestMeta(m))
                        }
                        .buttonStyle(.plain)
                    }
                }

                SideBySide {
                    Panel("In the vault") { vault(o) }
                } b: {
                    Panel("Notable days") { notableDays(notable["items"].array) }
                }

                Panel("Devices and apps") {
                    GridTable(rows: o["sources"].array, columns: [
                        .text("Source") { $0["source"].string ?? "" },
                        .text("Kind") { $0["kind"].string ?? "" },
                        .text("Samples", trailing: true) { Fmt.number($0["samples"].double, digits: 0) },
                        .text("Duplicates skipped", trailing: true) { Fmt.number($0["duplicates_skipped"].double, digits: 0) },
                        .text("Dates") { Fmt.range($0["first_date"].string, $0["last_date"].string) },
                    ]) { s in
                        NarrowRow(name: s["source"].string ?? "", value: Fmt.number(s["samples"].double, digits: 0),
                                  detail: [s["kind"].string ?? "", "\(Fmt.number(s["duplicates_skipped"].double, digits: 0)) duplicates skipped",
                                           Fmt.range(s["first_date"].string, s["last_date"].string)].filter { !$0.isEmpty }.joined(separator: " · "))
                    }
                }

                Panel("Coverage") { coverage(o["coverage"].array) }
                Notes(notes: o["notes"].strings)
            }
        }
    }

    private func latestMeta(_ m: JSON) -> String {
        var parts: [String] = []
        if let b = m["baseline_28d"].double { parts.append("28-day baseline \(Fmt.value(b, m["unit"].string))") }
        if let z = m["z"].double { parts.append(Fmt.z(z)) }
        return ([Fmt.date(m["date"].string)] + (narrow ? parts : [parts.joined(separator: " · ")]))
            .filter { !$0.isEmpty }.joined(separator: "\n")
    }

    @ViewBuilder private func notableDays(_ items: [JSON]) -> some View {
        if items.isEmpty { Text("No day stands out from its baseline.").foregroundStyle(.secondary) }
        ForEach(items, id: \.self) { e in
            Button { hub.showMetric(e["data"]["code"].string ?? "") } label: {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Circle().fill(Palette.event("metric_deviation")).frame(width: 7, height: 7)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(e["title"].string ?? "")
                        Text(Fmt.date(e["local_date"].string)).font(.caption).foregroundStyle(.secondary)
                    }
                    .multilineTextAlignment(.leading)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        Text("Days at least 2 SD from the metric’s own 28-day baseline.")
            .font(.caption).foregroundStyle(.secondary)
    }

    private struct Holding {
        let what: String, count: String, about: String
    }

    private func vault(_ o: JSON) -> some View {
        let events = o["events"].keyed(by: "type")
        let txn = o["transactions"][0], docs = o["documents"], items = o["items"].array
        func event(_ what: String, _ type: String, about: String? = nil) -> Holding {
            let e = events[type] ?? .null
            return Holding(what: what, count: e["count"].string ?? "0",
                           about: about ?? (e.isNull ? "" : Fmt.range(e["first_date"].string, e["last_date"].string)))
        }
        let rows = [
            Holding(what: "Raw objects", count: o["raw_objects"]["count"].string ?? "0", about: "last import \(Fmt.stamp(o["raw_objects"]["last_received"].string))"),
            event("Sleep sessions", "sleep"),
            event("Workouts", "workout"),
            event("Meetings", "meeting"),
            Holding(what: "Transactions", count: txn["count"].string ?? "0", about: txn.isNull ? "" :
                "\(Fmt.money(txn["counted_spend"].double ?? 0, "CNY")) counted spend · \(Fmt.range(txn["first_date"].string, txn["last_date"].string))"),
            event("Checkup reports", "checkup", about: (docs["count"].int ?? 0) > 0
                ? "\(docs["lab_results"].string ?? "0") lab values · \(docs["pending_review"].string ?? "0") waiting for review" : ""),
            event("Imaging studies", "imaging_study"),
            Holding(what: "Files", count: String(items.reduce(0) { $0 + ($1["count"].int ?? 0) }),
                    about: items.map { Fmt.count($0["count"].int ?? 0, $0["type"].string ?? "") }.joined(separator: " · ")),
        ]
        return GridTable(rows: rows, columns: [
            .text("What") { $0.what },
            .text("Count", trailing: true) { $0.count },
            .view("") { Text($0.about).foregroundStyle(.secondary) },
        ]) { NarrowRow(name: $0.what, value: $0.count, detail: $0.about) }
    }

    private func coverage(_ all: [JSON]) -> some View {
        let rows = all.enumerated()
            .sorted { ($0.element["category"].string ?? "", $0.offset) < ($1.element["category"].string ?? "", $1.offset) }
            .map(\.element)
        // Lab analytes are in the coverage too; they have reports, not a daily series.
        func open(_ r: JSON) { r["category"].string == "labs" ? hub.show(.labs) : hub.showMetric(r["code"].string ?? "") }
        return GridTable(rows: rows, columns: [
            .view("Metric") { r in LinkButton(r["display"].string ?? r["code"].string ?? "") { open(r) } },
            .view("Category") { Text($0["category"].string ?? "").foregroundStyle(.secondary) },
            .text("Dates") { Fmt.range($0["first_date"].string, $0["last_date"].string) },
            .text("Days", trailing: true) { Fmt.number($0["days_with_data"].double, digits: 0) },
            .text("Samples", trailing: true) { Fmt.number($0["samples"].double, digits: 0) },
        ]) { r in
            NarrowRow(name: r["display"].string ?? r["code"].string ?? "", value: Fmt.count(r["days_with_data"].int ?? 0, "day"),
                      detail: [r["category"].string ?? "", "\(Fmt.number(r["samples"].double, digits: 0)) samples",
                               Fmt.range(r["first_date"].string, r["last_date"].string)].filter { !$0.isEmpty }.joined(separator: " · "),
                      open: { open(r) })
        }
    }
}
