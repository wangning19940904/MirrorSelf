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
                .task {
                    Traces.clear()
                    model.remote.restore()
                    #if DEBUG
                    // `-section labs` opens a section at launch, for screenshots.
                    if let s = UserDefaults.standard.string(forKey: "section").flatMap(AppSection.init) { model.hub.show(s) }
                    #endif
                }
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
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        Group {
            switch model.remote.state {
            case .open:
                Group {
                    // Very large text needs the room a sidebar takes.
                    if width == .compact || textSize.isAccessibilitySize {
                        TabShell()
                    } else {
                        SidebarShell {
                            Text(model.hub.client?.home.description ?? "").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                .environment(\.account, AccountContext(remote: model.remote))
                .coveredWhenAway()
            case .signIn:
                SignInView(model.remote)
            }
        }
    }
}
