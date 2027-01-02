import MirrorSelfKit
import SwiftUI

/// Who is signed in here, the other devices that are, and the way out. The
/// way out is there whether or not the home answers: it may have moved.
struct AccountView: View {
    @Environment(Hub.self) private var hub
    @Environment(\.account) private var account
    @State private var ending: SessionInfo?
    @State private var leaving = false
    @State private var error: String?
    @State private var page: Loaded?
    @State private var problem: String?

    private struct Loaded: Sendable {
        let me: SessionInfo?
        /// Nil where the home has no sign-in sessions yet.
        let sessions: [SessionInfo]?
    }

    var body: some View {
        Form {
            if let problem {
                Section {
                    Label { Text(problem) } icon: { Image(systemName: "exclamationmark.triangle") }
                    Button("Try Again") { hub.reload() }
                }
            }
            here(page?.me)
            if let page {
                others(page.sessions, me: page.me)
            } else if problem == nil {
                Section { ProgressView().frame(maxWidth: .infinity) }
            }
            if let error { Section { Text(error).foregroundStyle(Palette.bad) } }
            if let remote = account.remote {
                Section {
                    Button("Sign out", role: .destructive) { leaving = true }
                        .confirmationDialog("Sign out of \(remote.home?.description ?? "this home")?" as String, isPresented: $leaving, titleVisibility: .visible) {
                            Button("Sign out", role: .destructive) { Task { await remote.signOut() } }
                        }
                } footer: {
                    Text(signedInWithGoogle
                        ? "Ends this device’s session at the home and removes its token from this device."
                        : "Removes the API token from this device. The token itself stays valid.")
                }
            }
        }
        .formStyle(.grouped)
        .refreshable { await load() }
        .task(id: hub.generation) { await load() }
    }

    private var signedInWithGoogle: Bool { hub.client?.hasSession == true }

    private func load() async {
        do {
            async let me = hub.call { try await $0.currentSession() }
            async let sessions = hub.call { try await $0.sessions() }
            let loaded = try await Loaded(me: me, sessions: sessions)
            guard !Task.isCancelled else { return }
            page = loaded
            problem = nil
        } catch is CancellationError {
        } catch {
            problem = error.localizedDescription
        }
    }

    // MARK: this device

    private func here(_ me: SessionInfo?) -> some View {
        Section("Signed in") {
            if let email = me?.email { row("Account", email) }
            row("Home", account.homeName ?? hub.client?.home.description ?? "–")
            if signedInWithGoogle {
                row("With", "Google")
                if let me {
                    row("This device", me.deviceName)
                    row("Since", Fmt.stamp(me.createdAt))
                    row("Ends", "\(Fmt.stamp(me.expiresAt)), if not used before")
                }
            } else {
                row("With", "the home’s API token")
            }
            if let notice = account.remote?.hubNotice { Text(notice).font(.footnote).foregroundStyle(.secondary) }
        }
    }

    private func row(_ name: String, _ value: String) -> some View {
        LabeledContent { Text(value).textSelection(.enabled) } label: { Text(name) }
    }

    // MARK: other devices

    @ViewBuilder private func others(_ sessions: [SessionInfo]?, me: SessionInfo?) -> some View {
        if let sessions {
            let rest = sessions.filter { !$0.current && $0.id != me?.id }
            Section {
                if rest.isEmpty { Text("No other device is signed in.").foregroundStyle(.secondary) }
                ForEach(rest) { s in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(s.deviceName).fontWeight(.medium)
                        Text([s.clientName, s.email ?? ""].filter { !$0.isEmpty && $0 != s.deviceName }.joined(separator: " · "))
                            .font(.footnote).foregroundStyle(.secondary)
                        Text("Signed in \(Fmt.stamp(s.createdAt)) · last used \(Fmt.stamp(s.lastUsedAt))" as String)
                            .font(.footnote).foregroundStyle(.secondary)
                        Button("End session", role: .destructive) { ending = s }
                            .buttonStyle(.borderless)
                            .confirmationDialog(Text("End the session of \(s.deviceName)?" as String),
                                                isPresented: Binding(get: { ending?.id == s.id }, set: { if !$0 { ending = nil } }),
                                                titleVisibility: .visible) {
                                Button("End session", role: .destructive) { end(s) }
                            } message: {
                                Text("It has to sign in again.")
                            }
                            .padding(.top, 2)
                            .accessibilityLabel(Text("End session of \(s.deviceName)" as String))
                    }
                }
            } header: {
                Text("Other signed-in devices")
            } footer: {
                Text("A session that is not used ends by itself.")
            }
        }
    }

    private func end(_ s: SessionInfo) {
        error = nil
        Task {
            do {
                try await hub.call { try await $0.endSession(s.id) }
                hub.reload()
            } catch is CancellationError {
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}

/// What the Account screen needs to know about how the home was opened.
public struct AccountContext {
    /// Set for a home that one signs in to.
    public var remote: RemoteHome?
    /// For a home on this Mac: where it is.
    public var homeName: String?

    public init(remote: RemoteHome? = nil, homeName: String? = nil) {
        self.remote = remote
        self.homeName = homeName
    }
}

extension EnvironmentValues {
    @Entry public var account = AccountContext()
}
