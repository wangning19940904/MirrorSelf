#if os(iOS)
import SwiftUI

/// What iOS would keep of a home on the device's disk without being asked.
public enum Traces {
    /// Saving an original goes through a copy in the app's own temporary
    /// folder. iOS takes it away when the file was saved, but not when the
    /// dialog was cancelled or the app ended. Call this at launch; nothing
    /// there is meant to outlive a run.
    public static func clear(in folder: URL = FileManager.default.temporaryDirectory) {
        let left = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for file in left { try? FileManager.default.removeItem(at: file) }
    }

    static func clear(named name: String) {
        try? FileManager.default.removeItem(at: FileManager.default.temporaryDirectory.appendingPathComponent(name))
    }
}

extension View {
    /// Hides the home while the app is not in front: iOS keeps a picture of
    /// the last screen and shows it in the app switcher. A sheet needs its own.
    public func coveredWhenAway() -> some View { modifier(CoveredWhenAway()) }
}

private struct CoveredWhenAway: ViewModifier {
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content.overlay {
            if phase != .active {
                Rectangle()
                    .fill(Color(uiColor: .systemBackground))
                    .overlay { Logo().frame(width: 72, height: 72) }
                    .ignoresSafeArea()
            }
        }
    }
}
#endif
