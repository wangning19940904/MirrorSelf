import MirrorSelfKit
import SwiftUI

// Text from the API is data. Show it with `Text(aString)` or
// `Text(verbatim:)`; a literal with "\(…)" in it makes a localized string,
// which reads Markdown. `SourceRulesTests` looks for that.

extension EnvironmentValues {
    /// One column: a phone, or any width with very large text. Tables turn
    /// into rows that wrap.
    @Entry var narrow = false
}

/// Loads `T` when `key` changes (or Reload is pressed) and shows it.
struct AsyncContent<T: Sendable, Content: View>: View {
    @Environment(Hub.self) private var hub
    let key: AnyHashable
    let load: @MainActor () async throws -> T
    @ViewBuilder let content: (T) -> Content

    @State private var value: T?
    @State private var error: String?

    init(key: AnyHashable = 0, load: @escaping @MainActor () async throws -> T, @ViewBuilder content: @escaping (T) -> Content) {
        self.key = key
        self.load = load
        self.content = content
    }

    var body: some View {
        Group {
            if let value {
                content(value)
                    .refreshable { await reload() }
                    .safeAreaInset(edge: .top, spacing: 0) {
                        // What is shown is from before; say so.
                        if let error { ErrorBar(text: error) { hub.reload() } }
                    }
            } else if let error {
                ContentUnavailableView {
                    Label("Couldn’t load", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(error)
                } actions: {
                    Button("Try Again") { hub.reload() }.buttonStyle(.bordered)
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: TaskKey(key: key, generation: hub.generation)) { await reload() }
    }

    private func reload() async {
        do {
            let v = try await load()
            guard !Task.isCancelled else { return }
            value = v
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = error.localizedDescription
        }
    }

    private struct TaskKey: Hashable {
        let key: AnyHashable
        let generation: Int
    }
}

struct ErrorBar: View {
    let text: String
    let retry: () -> Void

    var body: some View {
        HStack {
            Label { Text(text) } icon: { Image(systemName: "exclamationmark.triangle") }
            Spacer()
            Button("Try Again", action: retry)
        }
        .font(.callout)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(.bar)
    }
}

/// A scrolling page with a title line and consistent padding.
struct Page<Content: View>: View {
    @Environment(\.narrow) private var narrow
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
                    Text(subtitle).font(narrow ? .subheadline : .body).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                content()
            }
            .padding(.horizontal, narrow ? 16 : 24)
            .padding(.vertical, narrow ? 8 : 24)
            .frame(maxWidth: 1180, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Palette.page)
    }
}

private struct PanelBackground: ViewModifier {
    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .background(Palette.panel, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
        #else
        content.background(Palette.panel, in: RoundedRectangle(cornerRadius: 14))
        #endif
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
            if let title { Text(title).font(.headline).accessibilityAddTraits(.isHeader) }
            content()
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .modifier(PanelBackground())
    }
}

/// Two panels side by side where there is room for both.
struct SideBySide<A: View, B: View>: View {
    @Environment(\.narrow) private var narrow
    @ViewBuilder let a: () -> A
    @ViewBuilder let b: () -> B

    var body: some View {
        let layout = narrow ? AnyLayout(VStackLayout(spacing: 16)) : AnyLayout(HStackLayout(alignment: .top, spacing: 12))
        layout { a(); b() }
    }
}

struct CardGrid<Content: View>: View {
    @Environment(\.narrow) private var narrow
    @Environment(\.dynamicTypeSize) private var textSize
    @ViewBuilder let content: () -> Content

    var body: some View {
        let narrowest: CGFloat = textSize.isAccessibilitySize ? 300 : narrow ? 150 : 200
        LazyVGrid(columns: [GridItem(.adaptive(minimum: narrowest), spacing: 12, alignment: .top)], spacing: 12, content: content)
    }
}

struct StatCard: View {
    let label: String
    let value: String
    var meta: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).font(.callout).foregroundStyle(.secondary)
            #if os(macOS)
            Text(value).font(.system(size: 22, weight: .semibold)).monospacedDigit()
            #else
            Text(value).font(.title2.weight(.semibold)).monospacedDigit()
            #endif
            if let meta { Text(meta).font(.caption).foregroundStyle(.secondary) }
        }
        .multilineTextAlignment(.leading)
        .padding(14)
        // Cards in a row end at the same line.
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .modifier(PanelBackground())
        .accessibilityElement(children: .combine)
    }
}

/// Notes the API sends with a result (provenance, guardrails).
struct Notes: View {
    let notes: [String]

    var body: some View {
        if !notes.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(notes.indices, id: \.self) { Text(notes[$0]) }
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
            .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// A flag as it stands on the report. Every printed flag looks the same:
/// whether a value is high or low is the report's word, not this app's.
struct Flag: View {
    let text: String?

    var body: some View {
        if let text {
            Text(text).fontWeight(.bold).foregroundStyle(Palette.warn)
                .help("Flag as printed on the report")
                .accessibilityLabel(Text(verbatim: "flag as printed: \(text)"))
        }
    }
}

/// Puts its children in rows, starting a new one when the width is used up.
struct Flow: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = rows(proposal.width ?? .infinity, subviews)
        return CGSize(width: rows.map(\.width).max() ?? 0,
                      height: rows.map(\.height).reduce(0, +) + spacing * CGFloat(max(rows.count - 1, 0)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(bounds.width, subviews) {
            var x = bounds.minX
            for (i, size) in row.items {
                subviews[i].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += row.height + spacing
        }
    }

    private struct Row {
        var items: [(Int, CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func rows(_ width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows: [Row] = []
        for (i, view) in subviews.enumerated() {
            var size = view.sizeThatFits(.unspecified)
            // Longer than a whole row: let it wrap inside.
            if size.width > width { size = view.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if let last = rows.last, last.width + spacing + size.width <= width {
                rows[rows.count - 1].width += spacing + size.width
                rows[rows.count - 1].height = max(last.height, size.height)
                rows[rows.count - 1].items.append((i, size))
            } else {
                rows.append(Row(items: [(i, size)], width: size.width, height: size.height))
            }
        }
        return rows
    }
}

/// A table inside a scrolling page; on a narrow one each row is a small card
/// of its own making.
struct GridTable<Row, Narrow: View>: View {
    struct Column {
        let title: String
        var trailing = false
        let cell: (Row) -> AnyView
    }

    @Environment(\.narrow) private var narrow
    let rows: [Row]
    let columns: [Column]
    @ViewBuilder let row: (Row) -> Narrow

    var body: some View {
        if narrow {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(rows.indices, id: \.self) { i in
                    row(rows[i]).frame(maxWidth: .infinity, alignment: .leading)
                    if i < rows.count - 1 { Divider() }
                }
            }
        } else {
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
                        ForEach(columns.indices, id: \.self) { c in columns[c].cell(rows[r]) }
                    }
                    if r < rows.count - 1 { Divider().opacity(0.5) }
                }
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

/// A row on a narrow screen: a name with a value at the other end, and a line
/// about them below. At large text sizes the value moves under the name.
struct NarrowRow: View {
    @Environment(\.dynamicTypeSize) private var textSize
    let name: String
    var value = ""
    var detail = ""
    /// Set for a name that leads somewhere.
    var open: (() -> Void)?

    var body: some View {
        if let open {
            Button(action: open) { content }.buttonStyle(.plain)
        } else {
            content
        }
    }

    private var content: some View {
        let layout = textSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 12))
        return VStack(alignment: .leading, spacing: 2) {
            layout {
                Text(name).foregroundStyle(open == nil ? Color.primary : Palette.accent)
                if !textSize.isAccessibilitySize { Spacer(minLength: 0) }
                if !value.isEmpty { Text(value).monospacedDigit() }
            }
            if !detail.isEmpty { Text(detail).font(.footnote).foregroundStyle(.secondary) }
        }
        .multilineTextAlignment(.leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// A choice that can be switched on and off in a row of them.
struct Chip: View {
    let text: String
    var on = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(text)
                .font(.subheadline)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .foregroundStyle(on ? Palette.accent : .primary)
                .background(on ? Palette.accent.opacity(0.15) : Palette.panel, in: Capsule())
                .overlay(Capsule().strokeBorder(on ? AnyShapeStyle(Palette.accent) : AnyShapeStyle(.separator)))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// A button that reads like a link.
struct LinkButton: View {
    let title: String
    let action: () -> Void

    init(_ title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    var body: some View {
        Button(action: action) { Text(title).multilineTextAlignment(.leading) }
            .buttonStyle(.borderless)
            .tint(Palette.accent)
    }
}
