import SwiftUI

struct TimelineView: View {
    @Environment(Hub.self) private var hub
    @State private var types = ""
    @State private var range: MetricSelection.Range = .all
    @State private var items: [JSON] = []
    @State private var nextOffset: Int?
    @State private var loading = false
    @State private var error: String?

    static let filters: [(String, String)] = [
        ("", "Everything"), ("sleep", "Sleep"), ("workout", "Workouts"), ("meeting", "Meetings"),
        ("transaction", "Money"), ("metric_deviation", "Notable days"), ("checkup", "Checkups"), ("photo,document", "Files"),
    ]

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Picker("Show", selection: $types) {
                    ForEach(Self.filters, id: \.0) { Text($0.1).tag($0.0) }
                }
                .frame(width: 220)
                Spacer()
                Picker("Range", selection: $range) {
                    ForEach(MetricSelection.Range.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented)
                .frame(width: 300)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 10)
            Divider()
            List {
                ForEach(days, id: \.0) { day, events in
                    Section(Fmt.longDay(day)) {
                        ForEach(events, id: \.self) { TimelineRow(event: $0) }
                    }
                }
                if let error { Text(error).foregroundStyle(.red) }
                if nextOffset != nil {
                    Button(loading ? "Loading…" : "Load more") { Task { await load(reset: false) } }
                        .disabled(loading)
                } else if items.isEmpty && !loading {
                    Text("Nothing on the timeline for this filter.").foregroundStyle(.secondary)
                }
            }
            .listStyle(.inset)
        }
        .task(id: "\(types)|\(range.rawValue)|\(hub.generation)") { await load(reset: true) }
    }

    private var days: [(String, [JSON])] {
        var out: [(String, [JSON])] = []
        for e in items {
            let d = e["local_date"].string ?? ""
            if out.last?.0 == d { out[out.count - 1].1.append(e) } else { out.append((d, [e])) }
        }
        return out
    }

    private func load(reset: Bool) async {
        loading = true
        defer { loading = false }
        var q: [String: String?] = ["limit": "150", "offset": reset ? "0" : String(nextOffset ?? 0)]
        if !types.isEmpty { q["types"] = types }
        if range != .all { q["from"] = range.from }
        do {
            let d = try await hub.get("timeline", q)
            items = (reset ? [] : items) + d["items"].array
            nextOffset = d["next_offset"].int
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = error.localizedDescription
        }
    }
}

struct TimelineRow: View {
    let event: JSON
    @State private var expanded = false

    private static let hidden: Set<String> = ["observation_ids", "record_ids", "event_id", "fetched_at", "recurring_event_id", "raw_id"]
    private static let labels = ["sleep": "Sleep", "workout": "Workout", "meeting": "Meeting", "transaction": "Payment",
                                 "metric_deviation": "Notable", "checkup": "Checkup", "photo": "Photo", "document": "Document"]

    var body: some View {
        let type = event["type"].string ?? ""
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(["sleep", "checkup", "metric_deviation"].contains(type) ? "" : Fmt.time(event["start"].string))
                    .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    .frame(width: 58, alignment: .leading)
                Circle().fill(color(type)).frame(width: 8, height: 8)
                Text(event["title"].string ?? "")
                Spacer()
                Text(Self.labels[type] ?? Fmt.label(type)).font(.caption).foregroundStyle(.tertiary)
            }
            if expanded {
                Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 2) {
                    ForEach(details, id: \.0) { k, v in
                        GridRow {
                            Text(Fmt.label(k)).foregroundStyle(.secondary)
                            Text(v).textSelection(.enabled)
                        }
                    }
                }
                .font(.callout)
                .padding(.leading, 76)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { withAnimation(.easeOut(duration: 0.15)) { expanded.toggle() } }
    }

    private var details: [(String, String)] {
        event["data"].object.sorted { $0.key < $1.key }.compactMap { k, v in
            guard !Self.hidden.contains(k) else { return nil }
            let text: String?
            switch v {
            case .array(let a): text = a.map { $0["name"].string ?? $0.string ?? "" }.filter { !$0.isEmpty }.joined(separator: ", ")
            case .object: text = v["name"].string
            case .number(let n): text = Fmt.number(n)
            default: text = v.string
            }
            guard let text, !text.isEmpty else { return nil }
            return (k, text)
        }
    }

    private func color(_ type: String) -> Color {
        switch type {
        case "sleep": .purple
        case "workout": .green
        case "meeting": .blue
        case "transaction": .orange
        case "metric_deviation": .red
        case "checkup": .pink
        default: .teal
        }
    }
}
