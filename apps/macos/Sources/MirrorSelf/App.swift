import AppKit
import SwiftUI

@main
struct MirrorSelfApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var hub = Hub.shared

    var body: some Scene {
        Window("MirrorSelf", id: "main") {
            RootView()
                .environment(hub)
                .frame(minWidth: 980, minHeight: 640)
                .task { await hub.connect() }
        }
        .defaultSize(width: 1240, height: 820)
        .commands {
            CommandGroup(after: .toolbar) {
                Button("Reload") { hub.reload() }
                    .keyboardShortcut("r")
                    .disabled(hub.state != .ready)
                Button("Open Web Console") { NSWorkspace.shared.open(hub.baseURL) }
                    .keyboardShortcut("o", modifiers: [.command, .shift])
                    .disabled(hub.state != .ready)
            }
            CommandGroup(replacing: .newItem) {
                Button("Open Home…") { chooseHome(hub) }
                    .keyboardShortcut("o")
            }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated { Hub.shared.stop() }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

@MainActor
func chooseHome(_ hub: Hub) {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.showsHiddenFiles = true
    panel.message = "Choose a MirrorSelf home (the folder that holds api.token and the vault)."
    panel.prompt = "Open Home"
    panel.directoryURL = URL(fileURLWithPath: hub.homePath).deletingLastPathComponent()
    if panel.runModal() == .OK, let url = panel.url {
        Task { await hub.useHome(url.path) }
    }
}
