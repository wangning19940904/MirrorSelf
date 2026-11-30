import Charts
import SwiftUI

struct MoneyView: View {
    @Environment(Hub.self) private var hub
    @State private var direction = ""
    @State private var filter = ""

    struct Data {
        let first: JSON
        let txns: [JSON]
        let spend: [SeriesPoint]
    }

    var body: some View {
        AsyncContent(load: load) { (d: Data) in
            let sm = d.first["summary"]
            let currency = sm["currency"].string ?? "CNY"
            Page("Bills imported from Alipay, \(Fmt.range(sm["first_date"].string, sm["last_date"].string)).") {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 12)], spacing: 12) {
                    StatCard(label: "Counted spend", value: Fmt.money(sm["counted_spend"].double ?? 0, currency), meta: "paid expenses minus refunds")
                    StatCard(label: "Income", value: Fmt.money(sm["income"].double ?? 0, currency))
                    StatCard(label: "Transactions", value: sm["matched"].string ?? String(d.txns.count))
                    StatCard(label: "Merchants", value: String(Set(d.txns.compactMap { $0["counterparty"].string }).count))
                }
                Panel("Daily spend") {
                    Chart(d.spend) { p in
                        BarMark(x: .value("Date", p.date, unit: .day), y: .value(currency, p.value))
                            .foregroundStyle(.orange.gradient)
                    }
                    .frame(height: 180)
                }
                HStack(alignment: .top, spacing: 12) {
                    Panel("By category") { bars(sumBy("category", d.txns), currency) }
                    Panel("Top merchants") { bars(sumBy("counterparty", d.txns), currency) }
                }
                Panel {
                    HStack {
                        Text("Transactions").font(.headline)
                        Spacer()
                        Picker("Direction", selection: $direction) {
                            Text("All").tag("")
                            Text("Expenses").tag("expense")
                            Text("Income").tag("income")
                            Text("Other").tag("neutral")
                        }
                        .pickerStyle(.segmented).labelsHidden().frame(width: 300)
                        TextField("Filter by merchant, item or category", text: $filter)
                            .textFieldStyle(.roundedBorder).frame(width: 240)
                    }
                    let rows = shown(d.txns)
                    if rows.isEmpty {
                        Text("No transactions match.").foregroundStyle(.secondary)
                    } else {
                        GridTable(rows: rows, columns: [
                            .text("Date") { "\(Fmt.shortDate($0["local_date"].string)) \(($0["local_time"].string ?? "").dropFirst(11).prefix(5))" },
                            .text("Merchant") { $0["counterparty"].string ?? "–" },
                            .view("Item") { Text($0["item"].string ?? "").foregroundStyle(.secondary) },
                            .text("Category") { $0["category"].string ?? "" },
                            .view("Status") { Pill(text: $0["status"].string ?? $0["direction"].string ?? "") },
                            .text("Amount", trailing: true) { t in
                                let dir = t["direction"].string
                                return "\(dir == "income" ? "+" : dir == "expense" ? "−" : "")\(Fmt.money(t["amount"].double ?? 0, t["currency"].string))"
                            },
                            .view("Counted", trailing: true) { t in
                                if let c = t["counted_spend"].double, c != 0 {
                                    Text(Fmt.money(c, t["currency"].string)).monospacedDigit()
                                } else {
                                    Text("0").foregroundStyle(.tertiary).help(t["spend_rule"].string ?? "")
                                }
                            },
                        ])
                    }
                }
                Notes(notes: d.first["notes"].strings)
            }
        }
    }

    private func load() async throws -> Data {
        var pages: [JSON] = []
        var offset = 0
        for _ in 0..<20 {
            let d = try await hub.get("transactions", ["limit": "100", "offset": String(offset)])
            pages.append(d)
            guard let next = d["next_offset"].int else { break }
            offset = next
        }
        let first = pages.first ?? .null
        let sm = first["summary"]
        var spend: [SeriesPoint] = []
        if let from = sm["first_date"].string, let to = sm["last_date"].string {
            let s = try await hub.get("metrics/ms:spend/series", ["from": from, "to": to])
            spend = s["points"].array.compactMap { p in
                guard let date = Fmt.day(p["period"].string), let v = p["value"].double else { return nil }
                return SeriesPoint(date: date, period: p["period"].string ?? "", value: v, baseline: nil, z: nil, samples: nil)
            }
        }
        return Data(first: first, txns: pages.flatMap { $0["transactions"].array }, spend: spend)
    }

    private func shown(_ txns: [JSON]) -> [JSON] {
        let needle = filter.trimmingCharacters(in: .whitespaces).lowercased()
        return txns.filter { t in
            (direction.isEmpty || t["direction"].string == direction)
                && (needle.isEmpty || ["counterparty", "item", "category"].contains { (t[$0].string ?? "").lowercased().contains(needle) })
        }
    }

    private func sumBy(_ key: String, _ txns: [JSON]) -> [(String, Double)] {
        var totals: [String: Double] = [:]
        for t in txns {
            if let c = t["counted_spend"].double, c > 0 { totals[t[key].string ?? "–", default: 0] += c }
        }
        return totals.sorted { $0.value > $1.value }.prefix(10).map { ($0.key, $0.value) }
    }

    private func bars(_ rows: [(String, Double)], _ currency: String) -> some View {
        Chart(rows, id: \.0) { name, value in
            BarMark(x: .value(currency, value), y: .value("Name", name))
                .foregroundStyle(.orange.gradient)
                .annotation(position: .trailing) { Text(Fmt.money(value, currency)).font(.caption).foregroundStyle(.secondary) }
        }
        .chartXAxis(.hidden)
        .frame(height: CGFloat(max(rows.count, 1)) * 24 + 10)
    }
}
