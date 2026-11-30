import AppKit
import SwiftUI

struct RootView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        switch hub.state {
        case .ready:
            MainView()
        case .connecting:
            VStack(spacing: 12) {
                ProgressView()
                Text("Opening \(hub.homeDisplay)…").foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .noHome:
            ContentUnavailableView {
                Label("No MirrorSelf home at \(hub.homeDisplay)", systemImage: "externaldrive.badge.questionmark")
            } description: {
                Text("Create one with `mirrorself init`, or open an existing home.")
            } actions: {
                Button("Open Home…") { chooseHome(hub) }.buttonStyle(.borderedProminent)
                Button("Try Again") { Task { await hub.retry() } }
            }
        case .failed(let message):
            ContentUnavailableView {
                Label("Can't reach MirrorSelf", systemImage: "bolt.horizontal.circle")
            } description: {
                Text(message).textSelection(.enabled)
            } actions: {
                Button("Try Again") { Task { await hub.retry() } }.buttonStyle(.borderedProminent)
                Button("Open Home…") { chooseHome(hub) }
            }
        }
    }
}

struct MainView: View {
    @Environment(Hub.self) private var hub

    var body: some View {
        @Bindable var hub = hub
        NavigationSplitView {
            List(selection: Binding(get: { hub.section }, set: { if let s = $0 { hub.section = s } })) {
                ForEach(AppSection.allCases) { section in
                    Label(section.title, systemImage: section.icon)
                        .badge(section == .review ? hub.pendingReview : 0)
                        .tag(section)
                }
            }
            .navigationSplitViewColumnWidth(min: 180, ideal: 200)
            .safeAreaInset(edge: .bottom) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(hub.homeDisplay).font(.caption).lineLimit(1).truncationMode(.middle)
                    Text(hub.ownsServer ? "Server started by this app" : "Using a running server")
                        .font(.caption2).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
            }
        } detail: {
            detail
                .id(hub.section)
                .navigationTitle(hub.section.title)
                .toolbar {
                    ToolbarItemGroup(placement: .primaryAction) {
                        Button { NSWorkspace.shared.open(hub.baseURL) } label: {
                            Label("Open Web Console", systemImage: "safari")
                        }
                        .help("Open the same home in the web console")
                        Button { hub.reload() } label: {
                            Label("Reload", systemImage: "arrow.clockwise")
                        }
                        .help("Reload (⌘R)")
                    }
                }
        }
    }

    @ViewBuilder private var detail: some View {
        switch hub.section {
        case .overview: OverviewView()
        case .timeline: TimelineView()
        case .metrics: MetricsView()
        case .money: MoneyView()
        case .labs: LabsView()
        case .review: ReviewView()
        case .files: FilesView()
        case .search: SearchView()
        case .audit: AuditView()
        }
    }
}
