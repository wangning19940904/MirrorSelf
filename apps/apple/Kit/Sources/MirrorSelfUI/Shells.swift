import MirrorSelfKit
import SwiftUI

/// A screen that is opened from a section.
enum Route: Hashable {
    case section(AppSection)
    case transactions
    case analyte(Labs.Analyte)
}

struct SectionView: View {
    let section: AppSection

    var body: some View {
        content.navigationTitle(section.title)
    }

    @ViewBuilder private var content: some View {
        switch section {
        case .overview: OverviewView()
        case .timeline: TimelineView()
        case .metrics: MetricsView()
        case .money: MoneyView()
        case .labs: LabsView()
        case .review: ReviewView()
        case .files: FilesView()
        case .search: SearchView()
        case .audit: AuditView()
        case .account: AccountView()
        }
    }
}

private struct RouteView: View {
    let route: Route

    var body: some View {
        switch route {
        case .section(let s): SectionView(section: s)
        case .transactions: TransactionsView()
        case .analyte(let a): AnalyteView(analyte: a)
        }
    }
}

/// Every section in a sidebar, for a Mac or a wide iPad window.
public struct SidebarShell<Footer: View>: View {
    @Environment(Hub.self) private var hub
    @Environment(\.dynamicTypeSize) private var textSize
    @State private var path: [Route] = []
    @ScaledMetric(relativeTo: .body) private var sidebar: CGFloat = 210
    /// The width next to the sidebar.
    @State private var width: CGFloat = .infinity
    private let footer: Footer
    private let openConsole: (() -> Void)?

    public init(openConsole: (() -> Void)? = nil, @ViewBuilder footer: () -> Footer) {
        self.footer = footer()
        self.openConsole = openConsole
    }

    public var body: some View {
        NavigationSplitView {
            List(selection: Binding(get: { hub.section }, set: { (s: AppSection?) in if let s { hub.section = s } })) {
                ForEach(AppSection.allCases) { section in
                    Label(section.title, systemImage: section.icon)
                        .badge(section == .review ? hub.pendingReview : 0)
                        .tag(section)
                }
            }
            .navigationTitle("MirrorSelf")
            .navigationSplitViewColumnWidth(min: 180, ideal: sidebar)
            .safeAreaInset(edge: .bottom) {
                footer
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    #if os(iOS)
                    .background(.bar)
                    #endif
            }
        } detail: {
            NavigationStack(path: $path) {
                ZStack {
                    // Takes the width there is; a section could want more.
                    Color.clear.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                    SectionView(section: hub.section).id(hub.section)
                }
                    #if os(iOS)
                    // The controls above a wide section take the place of a
                    // large title.
                    .navigationBarTitleDisplayMode(narrow ? .automatic : .inline)
                    #endif
                    .navigationDestination(for: Route.self) { RouteView(route: $0) }
                    .toolbar {
                        ToolbarItemGroup(placement: .primaryAction) {
                            if let openConsole {
                                Button(action: openConsole) { Label("Open Web Console", systemImage: "safari") }
                                    .help("Open the same home in the web console")
                            }
                            Button { hub.reload() } label: { Label("Reload", systemImage: "arrow.clockwise") }
                                .help("Reload (⌘R)")
                        }
                    }
            }
        }
        .environment(\.narrow, narrow)
        .onChange(of: hub.section) { path = [] }
        .originals(hub)
    }
}

extension SidebarShell {
    /// An iPad's sidebar leaves a phone's width in some windows, and very
    /// large text leaves no room for columns in any.
    private var narrow: Bool {
        #if os(macOS)
        textSize.isAccessibilitySize || width < 600
        #else
        textSize.isAccessibilitySize || width < 760
        #endif
    }
}

#if os(iOS)
/// The main sections in a tab bar and the rest behind a list, for a phone or
/// a narrow iPad window.
public struct TabShell: View {
    @Environment(Hub.self) private var hub
    @State private var tab: Tab = .section(.overview)
    @State private var paths: [Tab: [Route]] = [:]

    private enum Tab: Hashable {
        case section(AppSection)
        case more
    }

    private static let main: [AppSection] = [.overview, .timeline, .metrics, .money]
    private static let rest: [AppSection] = AppSection.allCases.filter { !main.contains($0) }

    public init() {}

    public var body: some View {
        TabView(selection: Binding(get: { tab }, set: choose)) {
            ForEach(Self.main) { section in
                stack(.section(section)) { SectionView(section: section) }
                    .tabItem { Label(section.title, systemImage: section.icon) }
                    .tag(Tab.section(section))
            }
            stack(.more) { more }
                .tabItem { Label("More", systemImage: "ellipsis.circle") }
                .badge(hub.pendingReview)
                .tag(Tab.more)
        }
        .environment(\.narrow, true)
        .onAppear { follow(hub.section) }
        .onChange(of: hub.section) { _, section in follow(section) }
        .originals(hub)
    }

    private func stack<V: View>(_ tab: Tab, @ViewBuilder _ root: () -> V) -> some View {
        NavigationStack(path: Binding(get: { paths[tab] ?? [] }, set: { moved(tab, $0) })) {
            root().navigationDestination(for: Route.self) { RouteView(route: $0) }
        }
    }

    private var more: some View {
        List(Self.rest) { section in
            NavigationLink(value: Route.section(section)) {
                HStack {
                    Label(section.title, systemImage: section.icon)
                    Spacer()
                    if section == .review, hub.pendingReview > 0 {
                        Text(String(hub.pendingReview)).foregroundStyle(.secondary)
                            .accessibilityLabel(Text("\(hub.pendingReview) waiting" as String))
                    }
                }
            }
        }
        .navigationTitle("More")
    }

    private func choose(_ t: Tab) {
        // A second tap on a tab goes back to its start, as everywhere.
        if t == tab { paths[t] = [] }
        tab = t
        if case .section(let s) = t { hub.section = s }
    }

    private func moved(_ t: Tab, _ path: [Route]) {
        paths[t] = path
        if t == .more, case .section(let s)? = path.last { hub.section = s }
    }

    /// Shows the section something in the app asked for.
    private func follow(_ section: AppSection) {
        if Self.main.contains(section) {
            tab = .section(section)
            return
        }
        let path = paths[.more] ?? []
        if path.last != .section(section) { paths[.more] = tab == .more ? path + [.section(section)] : [.section(section)] }
        tab = .more
    }
}
#endif
