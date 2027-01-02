import Charts
import MirrorSelfKit
import SwiftUI

struct SeriesPoint: Identifiable, Sendable {
    let date: Date
    let period: String
    let value: Double
    let baseline: Double?
    let z: Double?
    let samples: Int?
    var id: Date { date }
    var notable: Bool { (z.map(abs) ?? 0) >= 2 }
}

struct Series: Sendable {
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
    @Environment(\.narrow) private var narrow

    var body: some View {
        AsyncContent(load: { try await hub.get("metrics") }) { (codes: JSON) in
            let metrics = Metrics(codes)
            if metrics.available.isEmpty {
                ContentUnavailableView("No metrics yet", systemImage: "chart.xyaxis.line",
                                       description: Text("They appear once a Health export or another source is imported."))
            } else {
                charts(metrics)
            }
        }
    }

    private func charts(_ metrics: Metrics) -> some View {
        let shown = metrics.shown(hub.metrics)
        return AsyncContent(key: shown.all + [shown.range.rawValue, shown.bucket.rawValue], load: {
            try await loadSeries(shown, metrics)
        }) { (series: [Series]) in
            let dates = series.flatMap { $0.points.map(\.date) }
            let domain = (dates.min() ?? .now)...(dates.max() ?? .now)
            Page("Each day next to the metric’s own 28-day baseline. Add metrics to line them up on the same dates.") {
                if narrow { narrowControls(metrics) }
                ForEach(Array(series.enumerated()), id: \.element.code) { i, s in
                    MetricChart(series: s, domain: domain, bucket: shown.bucket,
                                onRemove: i == 0 ? nil : { hub.metrics.extra.removeAll { $0 == s.code } })
                }
                if narrow {
                    addMenu(metrics) { Label("Add a metric below", systemImage: "plus").frame(maxWidth: .infinity) }
                        .buttonStyle(.bordered)
                        .controlSize(.large)
                }
                Notes(notes: ["Values are informational, not medical advice. Baselines are the mean of the previous 28 days with data (at least 7)."])
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) { if !narrow { wideControls(metrics) } }
        .toolbar {
            if narrow {
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        bucketPicker.pickerStyle(.inline)
                    } label: {
                        Label("Group by", systemImage: "calendar")
                    }
                }
            }
        }
    }

    // MARK: controls

    private func wideControls(_ metrics: Metrics) -> some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    metricPicker(metrics).frame(maxWidth: 280, alignment: .leading)
                    addMenu(metrics) { Text("Add a metric below") }.fixedSize()
                    Spacer()
                    rangePicker.pickerStyle(.segmented).labelsHidden().frame(minWidth: 220, maxWidth: 280)
                    bucketPicker.pickerStyle(.segmented).labelsHidden().frame(minWidth: 150, maxWidth: 180)
                }
                presets
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 10)
            Divider()
        }
        .background(.bar)
    }

    private func narrowControls(_ metrics: Metrics) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Menu {
                metricPicker(metrics).pickerStyle(.inline)
            } label: {
                HStack {
                    Text(metrics.name(metrics.shown(hub.metrics).code)).font(.headline).multilineTextAlignment(.leading)
                    Image(systemName: "chevron.up.chevron.down").font(.caption)
                    Spacer(minLength: 0)
                }
                .padding(12)
                .background(Palette.panel, in: RoundedRectangle(cornerRadius: 12))
            }
            .tint(.primary)
            .accessibilityLabel(Text("Metric"))
            .accessibilityValue(Text(metrics.name(metrics.shown(hub.metrics).code)))
            rangePicker.pickerStyle(.segmented)
            ScrollView(.horizontal, showsIndicators: false) { presets }
                .scrollClipDisabled()
        }
    }

    private func metricPicker(_ metrics: Metrics) -> some View {
        Picker("Metric", selection: Binding(get: { metrics.shown(hub.metrics).code }, set: { hub.metrics.code = $0 })) {
            ForEach(metrics.categories, id: \.self) { cat in
                Section(Fmt.label(cat)) {
                    ForEach(metrics.inCategory(cat), id: \.self) { Text(metrics.name($0)).tag($0) }
                }
            }
        }
    }

    private func addMenu<L: View>(_ metrics: Metrics, @ViewBuilder label: () -> L) -> some View {
        Menu {
            ForEach(metrics.categories, id: \.self) { cat in
                Section(Fmt.label(cat)) {
                    ForEach(metrics.inCategory(cat), id: \.self) { code in
                        Button(metrics.name(code)) { hub.metrics.extra.append(code) }
                            .disabled(metrics.shown(hub.metrics).all.contains(code))
                    }
                }
            }
        } label: { label() }
    }

    private var rangePicker: some View {
        @Bindable var hub = hub
        return Picker("Range", selection: $hub.metrics.range) {
            ForEach(MetricSelection.Range.allCases) { Text($0.title).tag($0) }
        }
    }

    private var bucketPicker: some View {
        @Bindable var hub = hub
        return Picker("Group by", selection: $hub.metrics.bucket) {
            ForEach(MetricSelection.Bucket.allCases) { Text($0.title).tag($0) }
        }
    }

    private var presets: some View {
        HStack(spacing: 8) {
            Text("Try:").foregroundStyle(.secondary)
            preset("Meetings, sleep and resting heart rate", "ms:meeting_minutes", ["ms:sleep_asleep_total", "ms:resting_hr"], .all)
            preset("Spending and steps", "ms:spend", ["ms:steps"], .all)
            preset("Sleep and HRV", "ms:sleep_asleep_total", ["ms:hrv_sdnn"], .d90)
        }
        .font(.callout)
    }

    private func preset(_ title: String, _ code: String, _ extra: [String], _ range: MetricSelection.Range) -> some View {
        Button(title) { hub.metrics = MetricSelection(code: code, extra: extra, range: range, bucket: .day) }
            .buttonStyle(.bordered)
            .controlSize(.small)
    }

    private func loadSeries(_ sel: MetricSelection, _ metrics: Metrics) async throws -> [Series] {
        try await withThrowingTaskGroup(of: (Int, Series).self) { group in
            for (i, code) in sel.all.enumerated() {
                group.addTask { @MainActor in
                    let d = try await hub.call { try await $0.get("metrics", code, "series", query: ["from": sel.range.from, "bucket": sel.bucket.rawValue]) }
                    let day = sel.bucket == .day
                    let points = d["points"].array.compactMap { p -> SeriesPoint? in
                        guard let date = Fmt.day(p["period"].string), let v = p["value"].double else { return nil }
                        return SeriesPoint(date: date, period: p["period"].string ?? "", value: v,
                                           baseline: day ? p["baseline_28d"].double : nil,
                                           z: day ? p["z"].double : nil, samples: p["n_samples"].int)
                    }
                    return (i, Series(code: code, display: d["display"].string ?? code, unit: d["unit"].string,
                                      stat: d["stat"].string ?? "", bar: metrics.isSum(code), points: points, summary: d["summary"]))
                }
            }
            var out: [(Int, Series)] = []
            for try await r in group { out.append(r) }
            return out.sorted { $0.0 < $1.0 }.map(\.1)
        }
    }
}

/// The metrics this home has data for.
private struct Metrics {
    let available: [String: JSON]
    private let order: [String]

    init(_ codes: JSON) {
        let some = codes["items"].array.filter { ($0["days_with_data"].int ?? 0) > 0 }
        available = JSON.array(some).keyed(by: "code")
        order = some.compactMap { $0["code"].string }
    }

    var categories: [String] { Set(available.values.compactMap { $0["category"].string }).sorted() }
    func inCategory(_ c: String) -> [String] { order.filter { available[$0]?["category"].string == c } }
    func name(_ code: String) -> String { available[code]?["display"].string ?? code }
    func isSum(_ code: String) -> Bool { available[code]?["daily_stat"].string == "sum" }

    /// The selection with what this home does not have left out.
    func shown(_ sel: MetricSelection) -> MetricSelection {
        var s = sel
        if available[s.code] == nil { s.code = available[MetricSelection.usual] != nil ? MetricSelection.usual : order.first ?? s.code }
        s.extra = s.extra.filter { available[$0] != nil && $0 != s.code }
        return s
    }
}

struct MetricChart: View {
    @Environment(\.dynamicTypeSize) private var textSize
    @ScaledMetric(relativeTo: .caption) private var height: CGFloat = 190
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
                VStack(alignment: .leading, spacing: 1) {
                    Text(series.display).font(.headline)
                    Text([Fmt.unit(series.unit), "daily \(series.stat)", bucket == .day ? "" : "by \(bucket.rawValue)"].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if let onRemove { LinkButton("Remove", action: onRemove) }
            }
            if series.points.isEmpty {
                Text("No data in this range.").foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 120)
            } else {
                chart.frame(height: min(height, 320))
                if !series.bar && bucket == .day {
                    Flow(spacing: 14) {
                        legend(Rectangle().fill(Palette.accent).frame(width: 14, height: 2), "Daily value")
                        legend(Rectangle().fill(Palette.baseline).frame(width: 14, height: 1.5), "28-day baseline")
                        legend(Circle().fill(Palette.event("metric_deviation")).frame(width: 7, height: 7), "2 SD or more from baseline")
                    }
                    .font(.caption).foregroundStyle(.secondary)
                }
                summary
            }
        }
    }

    /// The points with the stretch of days they belong to: a line over a gap
    /// would show values nobody measured.
    private var stretches: [(stretch: Int, point: SeriesPoint)] {
        let gap: TimeInterval = 86_400 * (bucket == .day ? 7.5 : bucket == .week ? 21 : 62)
        var n = 0
        return series.points.enumerated().map { i, p in
            if i > 0, p.date.timeIntervalSince(series.points[i - 1].date) > gap { n += 1 }
            return (n, p)
        }
    }

    private var chart: some View {
        let few = series.points.count <= 40
        return Chart {
            ForEach(stretches, id: \.point.id) { stretch, p in
                if series.bar {
                    BarMark(x: .value("Date", p.date, unit: unitFor(bucket)), y: .value(axisUnit, scaled(p.value)))
                        .foregroundStyle(Palette.accent)
                } else {
                    LineMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(p.value)), series: .value("Series", "Value \(stretch)"))
                        .foregroundStyle(Palette.accent)
                    if let b = p.baseline {
                        LineMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(b)), series: .value("Series", "Baseline \(stretch)"))
                            .foregroundStyle(Palette.baseline)
                            .lineStyle(StrokeStyle(lineWidth: 1.5, dash: [4, 4]))
                    }
                    if p.notable || few {
                        PointMark(x: .value("Date", p.date), y: .value(axisUnit, scaled(p.value)))
                            .foregroundStyle(p.notable ? Palette.event("metric_deviation") : Palette.accent)
                            .symbolSize(p.notable ? 36 : 14)
                    }
                }
            }
            if let p = nearest {
                RuleMark(x: .value("Date", p.date, unit: unitFor(bucket)))
                    .foregroundStyle(.secondary.opacity(0.5))
                    .annotation(position: .top, spacing: 4, overflowResolution: .init(x: .fit(to: .chart), y: .fit(to: .chart))) { tip(p) }
            }
        }
        // Room at the end for the label of a tick on the last day.
        .chartXScale(domain: domain, range: .plotDimension(endPadding: 18))
        .chartYScale(domain: .automatic(includesZero: series.bar))
        .chartXSelection(value: $selected)
        .chartXAxis {
            AxisMarks { _ in
                AxisGridLine()
                AxisValueLabel(anchor: .top)
            }
        }
        .chartYAxis {
            AxisMarks { v in
                AxisGridLine()
                AxisValueLabel { if let d = v.as(Double.self) { Text(hours ? "\(Fmt.number(d, digits: 1))h" : Fmt.number(d)) } }
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
    }

    private func tip(_ p: SeriesPoint) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(bucket == .day ? Fmt.longDay(p.period) : "\(bucket == .week ? "Week of" : "Month of") \(Fmt.date(p.period))")
                .font(.caption.weight(.semibold))
            Text(Fmt.value(p.value, series.unit))
            if let b = p.baseline { Text("28-day baseline \(Fmt.value(b, series.unit))" as String).foregroundStyle(.secondary) }
            if let z = p.z { Text(Fmt.z(z)).foregroundStyle(.secondary) }
            if let n = p.samples, n > 0 { Text(Fmt.count(n, "sample")).foregroundStyle(.secondary) }
        }
        .font(.caption)
        .padding(6)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 6))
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
        let s = series.summary, u = series.unit
        let stats: [Detail] = [
            Detail(name: "Days", value: Fmt.number(s["n_days"].double, digits: 0)),
            Detail(name: "Mean", value: Fmt.value(s["mean"].double, u)),
            Detail(name: "SD", value: Fmt.number(s["sd"].double)),
            Detail(name: "Min", value: "\(Fmt.value(s["min"]["value"].double, u)) (\(Fmt.shortDate(s["min"]["date"].string)))"),
            Detail(name: "Max", value: "\(Fmt.value(s["max"]["value"].double, u)) (\(Fmt.shortDate(s["max"]["date"].string)))"),
            Detail(name: "First 7 days", value: Fmt.value(s["first_7_days_mean"].double, u)),
            Detail(name: "Last 7 days", value: Fmt.value(s["last_7_days_mean"].double, u)),
            Detail(name: "Trend / 30 days", value: s["slope_per_30_days"].double.map { "\($0 > 0 ? "+" : "")\(Fmt.number($0))" } ?? "–"),
        ]
        return LazyVGrid(columns: [GridItem(.adaptive(minimum: textSize.isAccessibilitySize ? 240 : 125), alignment: .topLeading)], alignment: .leading, spacing: 10) {
            ForEach(stats) { stat in
                VStack(alignment: .leading, spacing: 1) {
                    Text(stat.name).font(.caption).foregroundStyle(.secondary)
                    Text(stat.value).font(.callout.weight(.semibold)).monospacedDigit()
                }
                .accessibilityElement(children: .combine)
            }
        }
    }
}
