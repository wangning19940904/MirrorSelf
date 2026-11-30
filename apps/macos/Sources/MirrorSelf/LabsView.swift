import SwiftUI

struct LabsView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        AsyncContent(load: {
            async let docs = hub.get("documents")
            async let cmp = hub.get("labs/compare")
            async let labs = hub.get("labs")
            return try await (docs, cmp, labs)
        }) { (docs: JSON, cmp: JSON, labs: JSON) in
            let reports = docs["items"].array.sorted { ($0["issued_at"].string ?? "") < ($1["issued_at"].string ?? "") }
            let analytes = cmp["analytes"].array
            let dates = Array(Set(analytes.flatMap { $0["points"].array.compactMap { $0["date"].string } })).sorted()
            let pending = labs["pending_review"].int ?? 0
            Page("\(labs["count"].string ?? "0") values from \(reports.count) checkup report\(reports.count == 1 ? "" : "s")\(pending > 0 ? ", plus \(pending) waiting for review" : "").") {
                Notes(notes: labs["notes"].strings)
                Panel("Reports") {
                    GridTable(rows: reports, columns: [
                        .text("Date") { Fmt.date($0["issued_at"].string) },
                        .text("Provider") { $0["provider"].string ?? "–" },
                        .text("Language") { $0["language"].string ?? "" },
                        .text("Pages", trailing: true) { $0["pages"].string ?? "" },
                        .text("Values", trailing: true) { $0["results"].string ?? "" },
                        .view("Review") { r in
                            if let n = r["pending_review"].int, n > 0 {
                                Button { hub.section = .review } label: { Pill(text: "\(n) waiting", tint: .orange) }
                                    .buttonStyle(.plain)
                            } else {
                                Text("–").foregroundStyle(.tertiary)
                            }
                        },
                        .view("") { r in
                            Button("Original…") {
                                Task { await hub.saveOriginal(rawId: r["raw_id"].string ?? "", suggestedName: r["title"].string) }
                            }
                            .buttonStyle(.link)
                        },
                    ])
                }
                Panel("Across reports") {
                    Text("Each value with its own report’s reference range and flag, as printed. Ranges differ between labs and years.")
                        .font(.callout).foregroundStyle(.secondary)
                    ScrollView(.horizontal) {
                        Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 8) {
                            GridRow {
                                Text("Analyte")
                                ForEach(dates, id: \.self) { Text(Fmt.date($0)) }
                            }
                            .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                            Divider()
                            ForEach(analytes, id: \.self) { a in
                                GridRow(alignment: .top) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(a["display"].string ?? "")
                                        Text([a["display_zh"].string, a["code"].string].compactMap { $0 }.joined(separator: " · "))
                                            .font(.caption).foregroundStyle(.secondary)
                                        if a["units_differ"].bool == true { Pill(text: "units differ") }
                                    }
                                    .frame(minWidth: 200, alignment: .leading)
                                    ForEach(dates, id: \.self) { d in cell(a["points"].array.first { $0["date"].string == d }) }
                                }
                                Divider().opacity(0.5)
                            }
                        }
                        .padding(.bottom, 6)
                    }
                    Text(dates.map { d in "\(Fmt.date(d)): \(reports.first { $0["issued_at"].string == d }?["provider"].string ?? "–")" }.joined(separator: " · "))
                        .font(.caption).foregroundStyle(.tertiary)
                }
            }
        }
    }

    @ViewBuilder private func cell(_ p: JSON?) -> some View {
        if let p {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 3) {
                    Text(p["value"].double.map { "\(Fmt.number($0)) \(Fmt.unit(p["unit"].string))" } ?? p["value_text"].string ?? "–")
                        .monospacedDigit()
                    if let flag = p["flag_as_printed"].string {
                        Text(flag).fontWeight(.bold).foregroundStyle(.orange).help("Flag as printed on the report")
                    }
                }
                if let ref = p["ref_text_as_printed"].string {
                    Text("ref \(ref)").font(.caption).foregroundStyle(.tertiary)
                }
            }
        } else {
            Text("–").foregroundStyle(.tertiary)
        }
    }
}
