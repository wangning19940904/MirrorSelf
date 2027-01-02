import MirrorSelfKit
import SwiftUI

struct LabsView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow

    private struct Loaded: Sendable {
        let reports: [JSON]
        let labs: JSON
        let analytes: [Labs.Analyte]
        let dates: [String]

        init(docs: JSON, compare: JSON, labs: JSON) {
            reports = docs["items"].array.sorted { ($0["issued_at"].string ?? "") < ($1["issued_at"].string ?? "") }
            self.labs = labs
            analytes = Labs.analytes(compare: compare, labs: labs)
            dates = Set(analytes.flatMap { $0.points.map(\.date) }).sorted()
        }

        func providers(on date: String) -> String {
            var seen: [String] = []
            for p in analytes.flatMap({ $0.on(date) }) where !seen.contains(p.provider) { seen.append(p.provider) }
            return seen.joined(separator: ", ")
        }
    }

    var body: some View {
        AsyncContent(load: {
            async let docs = hub.get("documents")
            async let compare = hub.call { try await $0.get("labs", "compare") }
            async let labs = hub.get("labs")
            return try await Loaded(docs: docs, compare: compare, labs: labs)
        }) { (d: Loaded) in
            Page(Labs.subtitle(labs: d.labs, reports: d.reports)) {
                Notes(notes: d.labs["notes"].strings)
                Panel("Reports") {
                    if d.reports.isEmpty { Text("No reports yet.").foregroundStyle(.secondary) }
                    reports(d.reports)
                }
                if !d.analytes.isEmpty {
                    Panel("Across reports") {
                        Text("Each value with its own report’s reference range and flag, as printed. Ranges differ between labs and years.")
                            .font(.callout).foregroundStyle(.secondary)
                        if narrow { list(d) } else { matrix(d) }
                    }
                }
            }
        }
    }

    // MARK: reports

    private func reports(_ rows: [JSON]) -> some View {
        GridTable(rows: rows, columns: [
            .text("Date") { Fmt.date($0["issued_at"].string) },
            .view("Kind") { r in
                VStack(alignment: .leading, spacing: 1) { Text(Labs.documentKind(r)); details(r) }
            },
            .text("Provider") { $0["provider"].string ?? "–" },
            .text("Language") { $0["language"].string ?? "" },
            .text("Pages", trailing: true) { Fmt.number($0["pages"].double, digits: 0) },
            .text("Values", trailing: true) { $0["results"].string ?? "" },
            .view("Review") { r in
                if let n = r["pending_review"].int, n > 0 { waiting(n) } else { Text("–").foregroundStyle(.secondary) }
            },
            .view("") { original($0) },
        ]) { r in
            VStack(alignment: .leading, spacing: 4) {
                NarrowRow(name: r["provider"].string ?? "–", value: Fmt.count(r["results"].int ?? 0, "value"),
                          detail: [Labs.documentKind(r), Fmt.date(r["issued_at"].string),
                                   r["pages"].int.map { Fmt.count($0, "page") } ?? "", r["language"].string ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                details(r)
                HStack(spacing: 12) {
                    original(r)
                    if let n = r["pending_review"].int, n > 0 { waiting(n) }
                }
            }
        }
    }

    private func details(_ r: JSON) -> some View {
        ForEach(Labs.documentDetails(r), id: \.self) { Text($0).font(.caption).foregroundStyle(.secondary) }
    }

    private func waiting(_ n: Int) -> some View {
        Button { hub.show(.review) } label: { Pill(text: "\(n) waiting", tint: Palette.warn) }.buttonStyle(.plain)
    }

    private func original(_ r: JSON) -> some View {
        LinkButton("Original…") { hub.showOriginal(r["raw_id"].string, name: r["title"].string) }
    }

    // MARK: across reports

    private func matrix(_ d: Loaded) -> some View {
        Group {
            ScrollView(.horizontal) {
                Grid(alignment: .topLeading, horizontalSpacing: 18, verticalSpacing: 8) {
                    GridRow {
                        Text("Analyte")
                        ForEach(d.dates, id: \.self) { Text(Fmt.date($0)) }
                    }
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Divider()
                    ForEach(d.analytes) { a in
                        GridRow {
                            name(a).frame(width: 220, alignment: .leading)
                            ForEach(d.dates, id: \.self) { date in
                                let points = a.on(date)
                                VStack(alignment: .leading, spacing: 6) {
                                    if points.isEmpty { Text("–").foregroundStyle(.secondary) }
                                    ForEach(points) { LabPoint(point: $0) }
                                }
                                .frame(maxWidth: 190, alignment: .leading)
                            }
                        }
                        Divider().opacity(0.5)
                    }
                }
                .padding(.bottom, 6)
            }
            Text(d.dates.map { "\(Fmt.date($0)): \(d.providers(on: $0))" }.joined(separator: " · "))
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func name(_ a: Labs.Analyte) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(a.name)
            Text(a.detail).font(.caption).foregroundStyle(.secondary)
            if a.unitsDiffer { Pill(text: "units differ") }
        }
        .multilineTextAlignment(.leading)
    }

    /// The newest value of each analyte; the older ones are one tap away.
    private func list(_ d: Loaded) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(d.analytes) { a in
                NavigationLink(value: Route.analyte(a)) {
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            name(a)
                            if let last = a.points.last {
                                ForEach(a.on(last.date)) { LabPoint(point: $0, showsPanel: false) }
                                Text([Fmt.date(last.date), a.points.count > 1 ? "\(a.points.count) values" : ""].filter { !$0.isEmpty }.joined(separator: " · "))
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 8)
                        Image(systemName: "chevron.forward").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                Divider()
            }
        }
    }
}

/// A value with its own report's flag, range and panel, all as printed.
private struct LabPoint: View {
    let point: Labs.Point
    var showsPanel = true

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(point.value).monospacedDigit()
                Flag(text: point.flag)
            }
            if let range = point.range { Text("ref \(range)" as String).font(.caption).foregroundStyle(.secondary) }
            if showsPanel, !point.panel.isEmpty {
                Text(point.panel).font(.caption).foregroundStyle(.secondary).help("Panel as printed on the report")
            }
        }
    }
}

/// One analyte across reports, newest first.
struct AnalyteView: View {
    let analyte: Labs.Analyte

    var body: some View {
        List {
            Section {
                ForEach(analyte.points.reversed()) { p in
                    VStack(alignment: .leading, spacing: 4) {
                        LabPoint(point: p)
                        Text([Fmt.date(p.date), p.provider].joined(separator: " · ")).font(.footnote).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } header: {
                Text(analyte.detail).textCase(nil)
            } footer: {
                Text("Each value with its own report’s reference range and flag, as printed. Ranges differ between labs and years."
                    + (analyte.unitsDiffer ? " The units differ between these reports." : ""))
            }
        }
        .navigationTitle(analyte.name)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}
