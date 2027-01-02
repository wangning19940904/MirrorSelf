import MirrorSelfKit
import SwiftUI

struct TimelineView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.narrow) private var narrow
    @State private var types = ""
    @State private var range: MetricSelection.Range = .all
    @State private var days: [Day] = []
    @State private var nextOffset: Int?
    @State private var loading = false
    @State private var error: String?

    private struct Day: Identifiable {
        let id: Int
        let date: String
        var events: [Entry]
    }

    private struct Entry: Identifiable {
        let id: Int
        let event: JSON
    }

    private static let filters: [(String, String)] = [
        ("", "Everything"), ("sleep", "Sleep"), ("workout", "Workouts"), ("meeting", "Meetings"),
        ("transaction", "Money"), ("metric_deviation", "Notable days"), ("checkup", "Checkups"),
        ("imaging_study", "Imaging"), ("photo,document", "Files"),
    ]

    var body: some View {
        List {
            if narrow {
                Section { chips }
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
            }
            ForEach(days) { day in
                Section(Fmt.longDay(day.date)) {
                    ForEach(day.events) { TimelineRow(event: $0.event) }
                }
            }
            if let error {
                HStack {
                    Text(error).foregroundStyle(Palette.bad)
                    Spacer()
                    Button("Try Again") { Task { await load(reset: days.isEmpty) } }
                }
            }
            if nextOffset != nil {
                Button(loading ? "Loading…" : "Load more") { Task { await load(reset: false) } }
                    .disabled(loading)
            } else if days.isEmpty && !loading && error == nil {
                Text("Nothing on the timeline for this filter.").foregroundStyle(.secondary)
            }
        }
        #if os(macOS)
        .listStyle(.inset)
        #else
        .listStyle(.insetGrouped)
        #endif
        .overlay { if days.isEmpty && loading { ProgressView() } }
        .refreshable { await load(reset: true) }
        .safeAreaInset(edge: .top, spacing: 0) { if !narrow { filterBar } }
        .toolbar {
            if narrow {
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        rangePicker.pickerStyle(.inline)
                    } label: {
                        Label("Range", systemImage: range == .all ? "calendar" : "calendar.badge.clock")
                    }
                    .accessibilityValue(Text(range.title))
                }
            }
        }
        .task(id: "\(types)|\(range.rawValue)|\(hub.generation)") { await load(reset: true) }
    }

    private var rangePicker: some View {
        Picker("Range", selection: $range) {
            ForEach(MetricSelection.Range.allCases) { Text($0.title).tag($0) }
        }
    }

    private var chips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(Self.filters, id: \.0) { value, title in
                    Chip(text: title, on: types == value) { types = value }
                }
            }
            .padding(.vertical, 1)
        }
        .scrollClipDisabled()
    }

    private var filterBar: some View {
        VStack(spacing: 0) {
            HStack {
                Picker("Show", selection: $types) {
                    ForEach(Self.filters, id: \.0) { Text($0.1).tag($0.0) }
                }
                .fixedSize()
                Spacer()
                rangePicker.pickerStyle(.segmented).labelsHidden().frame(width: 300)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 10)
            Divider()
        }
        .background(.bar)
    }

    private func load(reset: Bool) async {
        loading = true
        defer { loading = false }
        var q = ["limit": "150", "offset": reset ? "0" : String(nextOffset ?? 0)]
        if !types.isEmpty { q["types"] = types }
        if range != .all { q["from"] = range.from }
        do {
            let d = try await hub.get("timeline", query: q)
            guard !Task.isCancelled else { return }
            if reset { days = [] }
            var n = days.reduce(0) { $0 + $1.events.count }
            for e in d["items"].array {
                let date = e["local_date"].string ?? ""
                if days.last?.date != date { days.append(Day(id: days.count, date: date, events: [])) }
                days[days.count - 1].events.append(Entry(id: n, event: e))
                n += 1
            }
            nextOffset = d["next_offset"].int
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = error.localizedDescription
        }
    }
}

struct TimelineRow: View {
    @Environment(\.narrow) private var narrow
    let event: JSON
    @State private var expanded = false

    var body: some View {
        let type = event["type"].string ?? "", time = Timeline.time(event)
        VStack(alignment: .leading, spacing: 6) {
            Button { withAnimation(.easeOut(duration: 0.15)) { expanded.toggle() } } label: {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    if !narrow {
                        Text(time).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                            .frame(width: 58, alignment: .leading)
                    }
                    Circle().fill(Palette.event(type)).frame(width: 8, height: 8)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(event["title"].string ?? "").multilineTextAlignment(.leading)
                        if narrow {
                            Text([time, Timeline.typeLabel(type)].filter { !$0.isEmpty }.joined(separator: " · "))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer(minLength: 8)
                    if !narrow { Text(Timeline.typeLabel(type)).font(.caption).foregroundStyle(.secondary) }
                    Image(systemName: "chevron.forward").font(.caption2).foregroundStyle(.tertiary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint(expanded ? Text("Hides its details") : Text("Shows its details"))
            if expanded {
                DetailList(details: Timeline.details(event))
                    .font(.callout)
                    .padding(.leading, narrow ? 18 : 86)
            }
        }
    }
}

/// Names and values, side by side or, where there is no room, one above the other.
struct DetailList: View {
    @Environment(\.dynamicTypeSize) private var textSize
    let details: [Detail]

    var body: some View {
        if textSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(details) { d in
                    VStack(alignment: .leading, spacing: 0) {
                        Text(d.name).foregroundStyle(.secondary)
                        Text(d.value).textSelection(.enabled)
                    }
                }
            }
        } else {
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 3) {
                ForEach(details) { d in
                    GridRow {
                        Text(d.name).foregroundStyle(.secondary)
                        Text(d.value).textSelection(.enabled)
                    }
                }
            }
        }
    }
}
