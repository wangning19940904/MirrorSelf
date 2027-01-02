import Charts
import MirrorSelfKit
import SwiftUI

/// Every transaction of the home, with its summary and the spend per day.
struct Ledger: Sendable {
    let first: JSON
    let txns: [JSON]
    let spend: [SeriesPoint]

    var summary: JSON { first["summary"] }
    var currency: String { summary["currency"].string ?? "CNY" }

    @MainActor
    static func load(_ hub: Hub) async throws -> Ledger {
        var pages: [JSON] = []
        var offset = 0
        for _ in 0..<20 {
            let d = try await hub.get("transactions", query: ["limit": "100", "offset": String(offset)])
            pages.append(d)
            guard let next = d["next_offset"].int, next > offset else { break }
            offset = next
        }
        let first = pages.first ?? .null
        var spend: [SeriesPoint] = []
        if let from = first["summary"]["first_date"].string, let to = first["summary"]["last_date"].string {
            let s = try await hub.call { try await $0.get("metrics", "ms:spend", "series", query: ["from": from, "to": to]) }
            spend = s["points"].array.compactMap { p in
                guard let date = Fmt.day(p["period"].string), let v = p["value"].double else { return nil }
                return SeriesPoint(date: date, period: p["period"].string ?? "", value: v, baseline: nil, z: nil, samples: nil)
            }
        }
        return Ledger(first: first, txns: pages.flatMap { $0["transactions"].array }, spend: spend)
    }

    func shown(direction: String, filter: String) -> [JSON] {
        let needle = filter.trimmingCharacters(in: .whitespaces).lowercased()
        return txns.filter { t in
            (direction.isEmpty || t["direction"].string == direction)
                && (needle.isEmpty || ["counterparty", "item", "category"].contains { (t[$0].string ?? "").lowercased().contains(needle) })
        }
    }

    struct Total: Identifiable {
        let name: String, value: Double
        var id: String { name }
    }

    func totals(by key: String) -> [Total] {
        var totals: [String: Double] = [:]
        for t in txns {
            if let c = t["counted_spend"].double, c > 0 { totals[t[key].string ?? "–", default: 0] += c }
        }
        return totals.map { Total(name: $0.key, value: $0.value) }.sorted { ($1.value, $0.name) < ($0.value, $1.name) }
    }
}

private func amount(_ t: JSON) -> String {
    let sign = switch t["direction"].string { case "income": "+"; case "expense": "−"; default: "" }
    return sign + Fmt.money(t["amount"].double ?? 0, t["currency"].string)
}

private func moment(_ t: JSON) -> String {
    "\(Fmt.shortDate(t["local_date"].string)) \((t["local_time"].string ?? "").dropFirst(11).prefix(5))".trimmingCharacters(in: .whitespaces)
}

private struct DirectionPicker: View {
    @Binding var direction: String

    var body: some View {
        Picker("Direction", selection: $direction) {
            Text("All").tag("")
            Text("Expenses").tag("expense")
            Text("Income").tag("income")
            Text("Other").tag("neutral")
        }
        .pickerStyle(.segmented)
        .labelsHidden()
    }
}

struct MoneyView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow
    @ScaledMetric(relativeTo: .caption) private var chartHeight: CGFloat = 180
    @State private var direction = ""
    @State private var filter = ""
    @State private var limit = 100

    var body: some View {
        AsyncContent(load: { try await Ledger.load(hub) }) { (d: Ledger) in
            let sm = d.summary, currency = d.currency
            Page("Bills imported from Alipay, \(Fmt.range(sm["first_date"].string, sm["last_date"].string)).") {
                CardGrid {
                    StatCard(label: "Counted spend", value: Fmt.money(sm["counted_spend"].double ?? 0, currency), meta: "paid expenses minus refunds")
                    StatCard(label: "Income", value: Fmt.money(sm["income"].double ?? 0, currency))
                    StatCard(label: "Transactions", value: sm["matched"].string ?? String(d.txns.count))
                    StatCard(label: "Merchants", value: String(Set(d.txns.compactMap { $0["counterparty"].string }).count))
                }
                Panel("Daily spend") {
                    if d.spend.isEmpty {
                        Text("No data in this range.").foregroundStyle(.secondary)
                    } else {
                        Chart(d.spend) { p in
                            BarMark(x: .value("Date", p.date, unit: .day), y: .value(currency, p.value))
                                .foregroundStyle(Palette.event("transaction"))
                        }
                        .chartXScale(range: .plotDimension(endPadding: 18))
                        .chartXAxis {
                            AxisMarks { _ in
                                AxisGridLine()
                                AxisValueLabel(anchor: .top)
                            }
                        }
                        .frame(height: min(chartHeight, 300))
                        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
                    }
                }
                SideBySide {
                    Panel("By category") { TotalBars(totals: d.totals(by: "category"), currency: currency) }
                } b: {
                    Panel("Top merchants") { TotalBars(totals: d.totals(by: "counterparty"), currency: currency) }
                }
                if narrow {
                    NavigationLink(value: Route.transactions) {
                        HStack {
                            Text("All transactions").fontWeight(.semibold)
                            Spacer()
                            Text(sm["matched"].string ?? "").foregroundStyle(.secondary)
                            Image(systemName: "chevron.forward").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
                        }
                        .padding(16)
                        .background(Palette.panel, in: RoundedRectangle(cornerRadius: 14))
                    }
                    .buttonStyle(.plain)
                } else {
                    table(d)
                }
                Notes(notes: d.first["notes"].strings)
            }
        }
    }

    private func table(_ d: Ledger) -> some View {
        Panel {
            HStack {
                Text("Transactions").font(.headline)
                Spacer()
                DirectionPicker(direction: $direction).frame(width: 300)
                TextField("Filter by merchant, item or category", text: $filter)
                    .textFieldStyle(.roundedBorder).frame(width: 240)
            }
            let rows = d.shown(direction: direction, filter: filter)
            if rows.isEmpty {
                Text("No transactions match.").foregroundStyle(.secondary)
            } else {
                GridTable(rows: Array(rows.prefix(limit)), columns: [
                    .text("Date", moment),
                    .text("Merchant") { $0["counterparty"].string ?? "–" },
                    .view("Item") { Text($0["item"].string ?? "").foregroundStyle(.secondary) },
                    .text("Category") { $0["category"].string ?? "" },
                    .view("Status") { Pill(text: $0["status"].string ?? $0["direction"].string ?? "") },
                    .text("Amount", trailing: true, amount),
                    .view("Counted", trailing: true) { t in
                        if let c = t["counted_spend"].double, c != 0 {
                            Text(Fmt.money(c, t["currency"].string)).monospacedDigit()
                        } else {
                            Text("0").foregroundStyle(.secondary).help(t["spend_rule"].string ?? "")
                        }
                    },
                ]) { TransactionRow(txn: $0) }
                // Every row is laid out at once; thousands would take a while.
                if rows.count > limit {
                    Button("Show \(rows.count - limit) more" as String) { limit = rows.count }
                }
            }
        }
    }
}

private struct TotalBars: View {
    let totals: [Ledger.Total]
    let currency: String

    var body: some View {
        let top = totals.prefix(10), most = top.map(\.value).max() ?? 1
        if top.isEmpty { Text("No spending in these bills.").foregroundStyle(.secondary) }
        ForEach(top) { t in
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline) {
                    Text(t.name)
                    Spacer(minLength: 12)
                    Text(Fmt.money(t.value, currency)).monospacedDigit().foregroundStyle(.secondary)
                }
                GeometryReader { g in
                    Capsule().fill(.quaternary)
                    Capsule().fill(Palette.event("transaction")).frame(width: max(4, g.size.width * t.value / most))
                }
                .frame(height: 5)
                .accessibilityHidden(true)
            }
            .font(.callout)
            .accessibilityElement(children: .combine)
        }
    }
}

/// The transactions on a screen of their own, for a narrow window.
struct TransactionsView: View {
    @Environment(Hub.self) private var hub
    @State private var direction = ""
    @State private var filter = ""

    var body: some View {
        AsyncContent(load: { try await Ledger.load(hub) }) { (d: Ledger) in
            let rows = d.shown(direction: direction, filter: filter)
            List {
                Section {
                    DirectionPicker(direction: $direction)
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets())
                }
                Section {
                    if rows.isEmpty { Text("No transactions match.").foregroundStyle(.secondary) }
                    ForEach(rows.indices, id: \.self) { TransactionRow(txn: rows[$0]) }
                }
            }
        }
        .searchable(text: $filter, prompt: Text("Merchant, item or category"))
        .navigationTitle("Transactions")
    }
}

private struct TransactionRow: View {
    let txn: JSON

    var body: some View {
        let item = txn["item"].string ?? "", counted = txn["counted_spend"].double ?? 0
        VStack(alignment: .leading, spacing: 4) {
            NarrowRow(name: txn["counterparty"].string ?? "–", value: amount(txn),
                      detail: [item, txn["category"].string ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
            Flow {
                Text(moment(txn)).font(.footnote).foregroundStyle(.secondary).monospacedDigit()
                Pill(text: txn["status"].string ?? txn["direction"].string ?? "")
                Text(counted == 0 ? "counted 0" : "counted \(Fmt.money(counted, txn["currency"].string))" as String)
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
}
