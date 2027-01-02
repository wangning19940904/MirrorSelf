import MirrorSelfKit
import MirrorSelfUI
import SwiftUI
import UIKit

@main
struct MirrorSelfApp: App {
    @State private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .environment(model.hub)
                .tint(Palette.accent)
                .task { model.remote.restore() }
        }
    }
}

@MainActor
@Observable
final class AppModel {
    let hub: Hub
    let remote: RemoteHome

    init() {
        hub = Hub()
        remote = RemoteHome(hub: hub, client: "ios", device: UIDevice.current.name)
    }
}

struct RootView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.horizontalSizeClass) private var width
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Group {
            switch model.remote.state {
            case .open:
                Group {
                    if width == .compact {
                        TabShell()
                    } else {
                        SidebarShell {
                            Text(model.hub.client?.home.description ?? "").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                .environment(\.account, AccountContext(remote: model.remote))
            case .signIn:
                SignInView(model.remote)
            }
        }
        .overlay { if phase != .active { Cover() } }
    }
}

/// Hides the home while the app is not in front: iOS keeps a picture of the
/// last screen on disk and shows it in the app switcher.
private struct Cover: View {
    var body: some View {
        Rectangle()
            .fill(Color(uiColor: .systemBackground))
            .overlay { Logo().frame(width: 72, height: 72) }
            .ignoresSafeArea()
    }
}
