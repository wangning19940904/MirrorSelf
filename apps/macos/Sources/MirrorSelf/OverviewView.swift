import SwiftUI

struct OverviewView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: {
            async let o = hub.get("overview")
            async let n = hub.get("timeline", ["types": "metric_deviation", "limit": "6"])
            return try await (o, n)
        }) { (o: JSON, notable: JSON) in
            Page("What this home holds, and the latest value of each key metric next to its own 28-day baseline.") {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 12)], spacing: 12) {
                    ForEach(o["latest"].array, id: \.self) { m in
                        Button { hub.showMetric(m["code"].string ?? "") } label: {
                            StatCard(label: m["display"].string ?? "",
                                     value: Fmt.value(m["value"].double, m["unit"].string),
                                     meta: latestMeta(m))
                        }
                        .buttonStyle(.plain)
                    }
                }

                HStack(alignment: .top, spacing: 12) {
                    Panel("In the vault") { vault(o) }
                    Panel("Notable days") {
                        if notable["items"].array.isEmpty {
                            Text("No day stands out from its baseline.").foregroundStyle(.secondary)
                        }
                        ForEach(notable["items"].array, id: \.self) { e in
                            Button { hub.showMetric(e["data"]["code"].string ?? "") } label: {
                                HStack(alignment: .firstTextBaseline, spacing: 8) {
                                    Text(Fmt.shortDate(e["local_date"].string)).font(.caption).foregroundStyle(.secondary)
                                        .frame(width: 54, alignment: .leading)
                                    Circle().fill(.red).frame(width: 7, height: 7)
                                    Text(e["title"].string ?? "").multilineTextAlignment(.leading)
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                        Text("Days at least 2 SD from the metric’s own 28-day baseline.")
                            .font(.caption).foregroundStyle(.tertiary)
                    }
                }

                Panel("Devices and apps") {
                    GridTable(rows: o["sources"].array, columns: [
                        .text("Source") { $0["source"].string ?? "" },
                        .text("Kind") { $0["kind"].string ?? "" },
                        .text("Samples", trailing: true) { Fmt.number($0["samples"].double, digits: 0) },
                        .text("Duplicates skipped", trailing: true) { Fmt.number($0["duplicates_skipped"].double, digits: 0) },
                        .text("Dates") { Fmt.range($0["first_date"].string, $0["last_date"].string) },
                    ])
                }

                Panel("Coverage") {
                    GridTable(rows: o["coverage"].array.sorted { ($0["category"].string ?? "") < ($1["category"].string ?? "") }, columns: [
                        .view("Metric") { r in
                            Button(r["display"].string ?? "") { hub.showMetric(r["code"].string ?? "") }
                                .buttonStyle(.link)
                        },
                        .text("Category") { $0["category"].string ?? "" },
                        .text("Dates") { Fmt.range($0["first_date"].string, $0["last_date"].string) },
                        .text("Days", trailing: true) { Fmt.number($0["days_with_data"].double, digits: 0) },
                        .text("Samples", trailing: true) { Fmt.number($0["samples"].double, digits: 0) },
                    ])
                }
                Notes(notes: o["notes"].strings)
            }
        }
    }

    private func latestMeta(_ m: JSON) -> String {
        var parts = [Fmt.date(m["date"].string)]
        if let b = m["baseline_28d"].double { parts.append("28-day baseline \(Fmt.value(b, m["unit"].string))") }
        if let z = m["z"].double { parts.append(Fmt.z(z)) }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder private func vault(_ o: JSON) -> some View {
        let events = Dictionary(uniqueKeysWithValues: o["events"].array.map { ($0["type"].string ?? "", $0) })
        let txn = o["transactions"][0]
        let docs = o["documents"]
        let items = o["items"].array
        let rows: [(String, String, String)] = [
            ("Raw objects", o["raw_objects"]["count"].string ?? "0", "last import \(Fmt.stamp(o["raw_objects"]["last_received"].string))"),
            ("Sleep sessions", events["sleep"]?["count"].string ?? "0", Fmt.range(events["sleep"]?["first_date"].string, events["sleep"]?["last_date"].string)),
            ("Workouts", events["workout"]?["count"].string ?? "0", Fmt.range(events["workout"]?["first_date"].string, events["workout"]?["last_date"].string)),
            ("Meetings", events["meeting"]?["count"].string ?? "0", Fmt.range(events["meeting"]?["first_date"].string, events["meeting"]?["last_date"].string)),
            ("Transactions", txn["count"].string ?? "0", txn.isNull ? "" : "\(Fmt.money(txn["counted_spend"].double ?? 0, "CNY")) counted spend"),
            ("Checkup reports", docs["count"].string ?? "0", docs["count"].int ?? 0 > 0 ? "\(docs["lab_results"].string ?? "0") lab values · \(docs["pending_review"].string ?? "0") waiting for review" : ""),
            ("Files", String(items.reduce(0) { $0 + ($1["count"].int ?? 0) }), items.map { "\($0["count"].string ?? "0") \($0["type"].string ?? "")" }.joined(separator: " · ")),
        ]
        GridTable(rows: rows, columns: [
            .text("What") { $0.0 },
            .text("Count", trailing: true) { $0.1 },
            .view("") { Text($0.2).foregroundStyle(.secondary) },
        ])
    }
}
