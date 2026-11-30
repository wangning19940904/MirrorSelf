import Charts
import SwiftUI

struct SeriesPoint: Identifiable {
    let date: Date
    let period: String
    let value: Double
    let baseline: Double?
    let z: Double?
    let samples: Int?
    var id: Date { date }
    var notable: Bool { (z.map(abs) ?? 0) >= 2 }
}

struct Series {
    let code: String
    let display: String
    let unit: String?
    let stat: String
    let bar: Bool
    let points: [SeriesPoint]
    let summary: JSON
}

struct MetricsView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        @Bindable var hub = hub
        AsyncContent(load: { try await hub.get("metrics") }) { (codes: JSON) in
            let available = codes["items"].array.filter { ($0["days_with_data"].int ?? 0) > 0 }
            let info = Dictionary(uniqueKeysWithValues: available.map { ($0["code"].string ?? "", $0) })
            VStack(spacing: 0) {
                toolbar(available)
                Divider()
                AsyncContent(key: hub.metrics.all + [hub.metrics.range.rawValue, hub.metrics.bucket.rawValue], load: {
                    try await loadSeries(hub.metrics, info: info)
                }) { (series: [Series]) in
                    let dates = series.flatMap { $0.points.map(\.date) }
                    let domain = (dates.min() ?? .now)...(dates.max() ?? .now)
                    Page("Each day next to the metric’s own 28-day baseline. Add metrics to line them up on the same dates.") {
                        ForEach(Array(series.enumerated()), id: \.offset) { i, s in
                            MetricChart(series: s, domain: domain, bucket: hub.metrics.bucket,
                                        onRemove: i == 0 ? nil : { hub.metrics.extra.removeAll { $0 == s.code } })
                        }
                        Notes(notes: ["Values are informational, not medical advice. Baselines are the mean of the previous 28 days with data (at least 7)."])
                    }
                }
            }
        }
    }

    @ViewBuilder private func toolbar(_ available: [JSON]) -> some View {
        @Bindable var hub = hub
        let categories = Array(Set(available.compactMap { $0["category"].string })).sorted()
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Picker("Metric", selection: $hub.metrics.code) {
                    ForEach(categories, id: \.self) { cat in
                        Section(Fmt.label(cat)) {
                            ForEach(available.filter { $0["category"].string == cat }, id: \.self) { c in
                                Text(c["display"].string ?? "").tag(c["code"].string ?? "")
                            }
                        }
                    }
                }
                .frame(width: 260)
                Menu("Add a Metric Below") {
                    ForEach(categories, id: \.self) { cat in
                        Section(Fmt.label(cat)) {
                            ForEach(available.filter { $0["category"].string == cat }, id: \.self) { c in
                                Button(c["display"].string ?? "") {
                                    if let code = c["code"].string, !hub.metrics.all.contains(code) { hub.metrics.extra.append(code) }
                                }
                            }
                        }
                    }
                }
                .frame(width: 190)
                Spacer()
                Picker("Range", selection: $hub.metrics.range) {
                    ForEach(MetricSelection.Range.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden().frame(width: 280)
                Picker("Bucket", selection: $hub.metrics.bucket) {
                    ForEach(MetricSelection.Bucket.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden().frame(width: 180)
            }
            HStack(spacing: 8) {
                Text("Try:").foregroundStyle(.secondary)
                preset("Meetings, sleep and resting heart rate", "ms:meeting_minutes", ["ms:sleep_asleep_total", "ms:resting_hr"], .all)
                preset("Spending and steps", "ms:spend", ["ms:steps"], .all)
                preset("Sleep and HRV", "ms:sleep_asleep_total", ["ms:hrv_sdnn"], .d90)
            }
            .font(.callout)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
    }

    private func preset(_ title: String, _ code: String, _ extra: [String], _ range: MetricSelection.Range) -> some View {
        Button(title) { hub.metrics = MetricSelection(code: code, extra: extra, range: range, bucket: .day) }
            .buttonStyle(.bordered)
            .controlSize(.small)
    }

    private func loadSeries(_ sel: MetricSelection, info: [String: JSON]) async throws -> [Series] {
        try await withThrowingTaskGroup(of: (Int, Series).self) { group in
            for (i, code) in sel.all.enumerated() {
                group.addTask { @MainActor in
                    let d = try await hub.get("metrics/\(code)/series", ["from": sel.range.from, "bucket": sel.bucket.rawValue])
                    let day = sel.bucket == .day
                    let points = d["points"].array.compactMap { p -> SeriesPoint? in
                        guard let date = Fmt.day(p["period"].string), let v = p["value"].double else { return nil }
                        return SeriesPoint(date: date, period: p["period"].string ?? "", value: v,
                                           baseline: day ? p["baseline_28d"].double : nil,
                                           z: day ? p["z"].double : nil, samples: p["n_samples"].int)
                    }
                    let s = Series(code: code, display: d["display"].string ?? code, unit: d["unit"].string,
                                   stat: d["stat"].string ?? "", bar: info[code]?["daily_stat"].string == "sum",
                                   points: points, summary: d["summary"])
                    return (i, s)
                }
            }
            var out: [(Int, Series)] = []
            for try await r in group { out.append(r) }
            return out.sorted { $0.0 < $1.0 }.map(\.1)
        }
    }
}

struct MetricChart: View {
    let series: Series
    let domain: ClosedRange<Date>
    let bucket: MetricSelection.Bucket
    var onRemove: (() -> Void)?
    @State private var selected: Date?

    private var hours: Bool { series.unit == "min" && (series.points.map(\.value).max() ?? 0) >= 120 }
    private func scaled(_ v: Double) -> Double { hours ? v / 60 : v }
    private var axisUnit: String { hours ? "h" : Fmt.unit(series.unit) }

    var body: some View {
        Panel {
            HStack(alignment: .firstTextBaseline) {
                Text(series.display).font(.headline)
                Text("\(Fmt.unit(series.unit)) · daily \(series.stat)\(bucket == .day ? "" : " · by \(bucket.rawValue)")")
                    .foregroundStyle(.secondary)
                Spacer()
                if let onRemove { Button("Remove", action: onRemove).buttonStyle(.link) }
            }
            if series.points.isEmpty {
                Text("No data in this range.").foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 120)
            } else {
                chart.frame(height: 190)
                if !series.bar && bucket == .day {
                    HStack(spacing: 16) {
                        legend(Rectangle().fill(.blue).frame(width: 14, height: 2), "Daily value")
                        legend(Rectangle().fill(.gray).frame(width: 14, height: 1.5), "28-day baseline")
                        legend(Circle().fill(.red).frame(width: 7, height: 7), "2 SD or more from baseline")
                    }
                    .font(.caption).foregroundStyle(.secondary)
                }
                summary
            }
        }
    }

    private var chart: some View {
        Chart {
            ForEach(series.points) { p in
                if series.bar {
                    BarMark(x: .value("Date", p.date, unit: unitFor(bucket)), y: .value(axisUnit, scaled(p.value)))
                        .foregroundStyle(.blue.gradient)
                } else {
                    LineMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(p.value)), series: .value("Series", "Value"))
                        .foregroundStyle(.blue)
                        .interpolationMethod(.monotone)
                    if let b = p.baseline {
                        LineMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(b)), series: .value("Series", "Baseline"))
                            .foregroundStyle(.gray)
                            .lineStyle(StrokeStyle(lineWidth: 1.5, dash: [4, 4]))
                    }
                    if p.notable {
                        PointMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(p.value)))
                            .foregroundStyle(.red)
                            .symbolSize(36)
                    }
                }
            }
            if let p = nearest {
                RuleMark(x: .value("Date", p.date))
                    .foregroundStyle(.secondary.opacity(0.5))
                    .annotation(position: .top, spacing: 4, overflowResolution: .init(x: .fit(to: .chart), y: .disabled)) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(bucket == .day ? Fmt.longDay(p.period) : "\(bucket == .week ? "Week of" : "Month of") \(Fmt.date(p.period))")
                                .font(.caption.weight(.semibold))
                            Text(Fmt.value(p.value, series.unit))
                            if let b = p.baseline { Text("28-day baseline \(Fmt.value(b, series.unit))").foregroundStyle(.secondary) }
                            if let z = p.z { Text(Fmt.z(z)).foregroundStyle(.secondary) }
                        }
                        .font(.caption)
                        .padding(6)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 6))
                    }
            }
        }
        .chartXScale(domain: domain)
        .chartYScale(domain: .automatic(includesZero: series.bar))
        .chartXSelection(value: $selected)
        .chartYAxis {
            AxisMarks { v in
                AxisGridLine()
                AxisValueLabel { if let d = v.as(Double.self) { Text(hours ? "\(Fmt.number(d, digits: 1))h" : Fmt.number(d)) } }
            }
        }
    }

    private var nearest: SeriesPoint? {
        guard let selected else { return nil }
        return series.points.min { abs($0.date.timeIntervalSince(selected)) < abs($1.date.timeIntervalSince(selected)) }
    }

    private func unitFor(_ b: MetricSelection.Bucket) -> Calendar.Component {
        switch b {
        case .day: .day
        case .week: .weekOfYear
        case .month: .month
        }
    }

    private func legend<V: View>(_ swatch: V, _ text: String) -> some View {
        HStack(spacing: 5) { swatch; Text(text) }
    }

    private var summary: some View {
        let s = series.summary
        let u = series.unit
        let slope = s["slope_per_30_days"].double
        let stats: [(String, String)] = [
            ("Days", Fmt.number(s["n_days"].double, digits: 0)),
            ("Mean", Fmt.value(s["mean"].double, u)),
            ("SD", Fmt.number(s["sd"].double)),
            ("Min", "\(Fmt.value(s["min"]["value"].double, u)) (\(Fmt.shortDate(s["min"]["date"].string)))"),
            ("Max", "\(Fmt.value(s["max"]["value"].double, u)) (\(Fmt.shortDate(s["max"]["date"].string)))"),
            ("First 7 days", Fmt.value(s["first_7_days_mean"].double, u)),
            ("Last 7 days", Fmt.value(s["last_7_days_mean"].double, u)),
            ("Trend / 30 days", slope.map { "\($0 > 0 ? "+" : "")\(Fmt.number($0))" } ?? "–"),
        ]
        return HStack(alignment: .top, spacing: 22) {
            ForEach(stats, id: \.0) { k, v in
                VStack(alignment: .leading, spacing: 1) {
                    Text(k).font(.caption).foregroundStyle(.secondary)
                    Text(v).font(.callout.weight(.semibold)).monospacedDigit()
                }
            }
        }
    }
}
