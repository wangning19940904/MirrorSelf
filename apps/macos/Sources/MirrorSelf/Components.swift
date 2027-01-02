import SwiftUI

/// Loads `T` when `key` changes (or Reload is pressed) and shows it.
struct AsyncContent<T, Content: View>: View {
    @Environment(Hub.self) private var hub
    let key: AnyHashable
    let load: () async throws -> T
    @ViewBuilder let content: (T) -> Content

    @State private var value: T?
    @State private var error: String?

    init(key: AnyHashable = 0, load: @escaping () async throws -> T, @ViewBuilder content: @escaping (T) -> Content) {
        self.key = key
        self.load = load
        self.content = content
    }

    var body: some View {
        Group {
            if let value {
                content(value)
            } else if let error {
                ContentUnavailableView("Couldn't load", systemImage: "exclamationmark.triangle", description: Text(error))
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: TaskKey(key: key, generation: hub.generation)) {
            do {
                let v = try await load()
                value = v
                error = nil
            } catch is CancellationError {
            } catch {
                if (error as? URLError)?.code == .cancelled { return }
                self.error = error.localizedDescription
            }
        }
    }

    private struct TaskKey: Hashable {
        let key: AnyHashable
        let generation: Int
    }
}

/// A scrolling page with a title line and consistent padding.
struct Page<Content: View>: View {
    let subtitle: String?
    @ViewBuilder let content: () -> Content

    init(_ subtitle: String? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.subtitle = subtitle
        self.content = content
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let subtitle {
                    Text(subtitle).foregroundStyle(.secondary)
                }
                content()
            }
            .padding(24)
            .frame(maxWidth: 1180, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// A titled panel.
struct Panel<Content: View>: View {
    let title: String?
    @ViewBuilder let content: () -> Content

    init(_ title: String? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title { Text(title).font(.headline) }
            content()
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
    }
}

struct StatCard: View {
    let label: String
    let value: String
    var meta: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).font(.callout).foregroundStyle(.secondary)
            Text(value).font(.system(size: 22, weight: .semibold)).monospacedDigit()
            if let meta { Text(meta).font(.caption).foregroundStyle(.tertiary) }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
    }
}

/// Notes the API sends with a result (provenance, guardrails).
struct Notes: View {
    let notes: [String]

    var body: some View {
        if !notes.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(notes, id: \.self) { Text($0) }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            .padding(.leading, 10)
            .overlay(alignment: .leading) { Rectangle().fill(.separator).frame(width: 3) }
        }
    }
}

struct Pill: View {
    let text: String
    var tint: Color = .secondary

    var body: some View {
        Text(text)
            .font(.caption.weight(.semibold))
            .padding(.horizontal, 7)
            .padding(.vertical, 1)
            .foregroundStyle(tint)
            .background(tint.opacity(0.12), in: Capsule())
    }
}

/// A simple table for use inside a scrolling page.
struct GridTable<Row>: View {
    struct Column {
        let title: String
        var trailing = false
        let cell: (Row) -> AnyView
    }

    let rows: [Row]
    let columns: [Column]

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 7) {
            GridRow {
                ForEach(columns.indices, id: \.self) { i in
                    Text(columns[i].title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        .gridColumnAlignment(columns[i].trailing ? .trailing : .leading)
                }
            }
            Divider()
            ForEach(rows.indices, id: \.self) { r in
                GridRow(alignment: .firstTextBaseline) {
                    ForEach(columns.indices, id: \.self) { c in
                        columns[c].cell(rows[r])
                    }
                }
                if r < rows.count - 1 { Divider().opacity(0.5) }
            }
        }
    }
}

extension GridTable.Column {
    static func text(_ title: String, trailing: Bool = false, _ f: @escaping (Row) -> String) -> Self {
        .init(title: title, trailing: trailing) { row in AnyView(Text(f(row)).monospacedDigit()) }
    }

    static func view<V: View>(_ title: String, trailing: Bool = false, @ViewBuilder _ f: @escaping (Row) -> V) -> Self {
        .init(title: title, trailing: trailing) { row in AnyView(f(row)) }
    }
}
