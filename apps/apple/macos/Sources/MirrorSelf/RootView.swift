import MirrorSelfKit
import MirrorSelfUI
import SwiftUI

struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.mode {
        case .thisMac: LocalRoot()
        case .address: RemoteRoot()
        }
    }
}

private struct RemoteRoot: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.remote.state {
        case .open:
            SidebarShell(openConsole: model.openConsole) {
                Footer(home: model.hub.client?.home.description ?? "", about: "Home at an address")
            }
            .environment(\.account, AccountContext(remote: model.remote))
        case .signIn:
            SignInView(model.remote) {
                Divider()
                Button("Open the Home on This Mac") { Task { await model.openThisMac() } }
            }
        }
    }
}

private struct LocalRoot: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let local = model.local
        switch local.state {
        case .ready:
            SidebarShell(openConsole: model.openConsole) {
                Footer(home: local.homeDisplay, about: local.ownsServer ? "Server started by this app" : "Using a running server")
            }
            .environment(\.account, AccountContext(homeName: local.homeDisplay))
        case .connecting:
            VStack(spacing: 12) {
                ProgressView()
                Text("Opening \(local.homeDisplay)…" as String).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .noHome:
            ContentUnavailableView {
                Label { Text("No MirrorSelf home at \(local.homeDisplay)" as String) } icon: { Image(systemName: "externaldrive.badge.questionmark") }
            } description: {
                Text("Create one with `mirrorself init`, open an existing home, or sign in to one at an address.")
            } actions: {
                HStack {
                    Button("Open Home…") { model.chooseHome() }.buttonStyle(.borderedProminent)
                    Button("Open Home at Address…") { model.openAddress() }
                    Button("Try Again") { Task { await local.retry() } }
                }
                .fixedSize()
            }
        case .failed(let message):
            ContentUnavailableView {
                Label("Can’t reach MirrorSelf", systemImage: "bolt.horizontal.circle")
            } description: {
                Text(message).textSelection(.enabled)
            } actions: {
                HStack {
                    Button("Try Again") { Task { await local.retry() } }.buttonStyle(.borderedProminent)
                    Button("Open Home…") { model.chooseHome() }
                    Button("Open Home at Address…") { model.openAddress() }
                }
                .fixedSize()
            }
        }
    }
}

private struct Footer: View {
    let home: String
    let about: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(home).font(.caption).lineLimit(1).truncationMode(.middle).help(home)
            Text(about).font(.caption2).foregroundStyle(.secondary)
        }
    }
}
