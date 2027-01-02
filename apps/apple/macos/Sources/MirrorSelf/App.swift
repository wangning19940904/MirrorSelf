import AppKit
import MirrorSelfKit
import MirrorSelfUI
import SwiftUI

@main
struct MirrorSelfApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel.shared

    var body: some Scene {
        Window("MirrorSelf", id: "main") {
            RootView()
                .environment(model)
                .environment(model.hub)
                .tint(Palette.accent)
                .frame(minWidth: 980, minHeight: 640)
                .task { await model.start() }
        }
        .defaultSize(width: 1240, height: 820)
        .commands {
            CommandGroup(after: .toolbar) {
                Button("Reload") { model.hub.reload() }
                    .keyboardShortcut("r")
                    .disabled(!model.isOpen)
                Button("Open Web Console") { model.openConsole() }
                    .keyboardShortcut("o", modifiers: [.command, .shift])
                    .disabled(!model.isOpen)
            }
            CommandGroup(replacing: .newItem) {
                Button("Open Home…") { model.chooseHome() }
                    .keyboardShortcut("o")
                Button("Open Home at Address…") { model.openAddress() }
                    .keyboardShortcut("l")
                    .disabled(model.mode == .address)
            }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        // For looking at the app in the other appearance during development.
        switch ProcessInfo.processInfo.environment["MIRRORSELF_APPEARANCE"] {
        case "dark": NSApp.appearance = NSAppearance(named: .darkAqua)
        case "light": NSApp.appearance = NSAppearance(named: .aqua)
        default: break
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated { AppModel.shared.local.stop() }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

/// Which home the window shows: one on this Mac, or one at an address.
@MainActor
@Observable
final class AppModel {
    static let shared = AppModel()

    enum Mode: String { case thisMac, address }

    let hub: Hub
    let local: LocalHome
    let remote: RemoteHome
    private(set) var mode: Mode

    private init() {
        hub = Hub()
        local = LocalHome(hub: hub)
        remote = RemoteHome(hub: hub, client: "macos", device: Host.current().localizedName ?? "Mac")
        mode = UserDefaults.standard.string(forKey: "homeMode").flatMap(Mode.init) ?? .thisMac
    }

    var isOpen: Bool { hub.client != nil }

    func start() async {
        switch mode {
        case .thisMac: await local.connect()
        case .address: remote.restore()
        }
    }

    func openAddress() {
        guard mode != .address else { return }
        local.close()
        switchTo(.address)
        remote.restore()
    }

    func openThisMac() async {
        leaveAddress()
        await local.connect()
    }

    func chooseHome() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.showsHiddenFiles = true
        panel.message = "Choose a MirrorSelf home (the folder that holds api.token and the vault)."
        panel.prompt = "Open Home"
        panel.directoryURL = URL(fileURLWithPath: local.homePath).deletingLastPathComponent()
        if panel.runModal() == .OK, let url = panel.url {
            leaveAddress()
            Task { await local.useHome(url.path) }
        }
    }

    private func leaveAddress() {
        guard mode == .address else { return }
        remote.leave()
        hub.close()
        switchTo(.thisMac)
    }

    private func switchTo(_ m: Mode) {
        mode = m
        UserDefaults.standard.set(m.rawValue, forKey: "homeMode")
    }

    func openConsole() {
        if let url = hub.client?.home.url { NSWorkspace.shared.open(url) }
    }
}
