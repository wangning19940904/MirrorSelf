import AuthenticationServices
import MirrorSelfKit
import SwiftUI

/// The home's address, then the ways in that the home offers.
public struct SignInView<Other: View>: View {
    @Environment(\.webAuthenticationSession) private var browser
    @Environment(\.dynamicTypeSize) private var textSize
    private let remote: RemoteHome
    private let other: () -> Other

    @State private var address = ""
    /// The home that answered, and how one can sign in to it.
    @State private var found: Found?
    @State private var usesToken = false
    @State private var token = ""
    @State private var busy = false
    @State private var error: String?
    @FocusState private var focus: Field?

    private struct Found: Equatable {
        let home: HomeAddress
        let methods: [SignInMethod]
    }

    private enum Field { case address, token }

    /// `other` offers another way to open a home, where there is one.
    public init(_ remote: RemoteHome, @ViewBuilder other: @escaping () -> Other = { EmptyView() }) {
        self.remote = remote
        self.other = other
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 10) {
                    Logo().frame(width: 34, height: 34)
                    Text("MirrorSelf").font(.title2.weight(.bold))
                }
                .accessibilityElement(children: .combine)
                Text("Sign in to your home").font(.title.weight(.semibold)).accessibilityAddTraits(.isHeader)
                if let message = remote.message { Text(message).foregroundStyle(.secondary) }
                if let found { ways(found) } else { addressForm }
                if let error { Text(error).foregroundStyle(Palette.bad).accessibilityAddTraits(.updatesFrequently) }
                other()
            }
            .padding(24)
            .frame(maxWidth: 460, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(Palette.page)
        .disabled(busy)
        .overlay(alignment: .top) { if busy { ProgressView().padding(.top, 12) } }
        .task {
            guard address.isEmpty, let home = remote.home else { return }
            address = home.isSecure ? home.description : home.origin
            await look()
        }
    }

    // MARK: the address

    private var addressForm: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Home address").font(.subheadline.weight(.semibold))
                TextField("Home address", text: $address, prompt: Text(verbatim: "https://home.example.com"))
                    .textFieldStyle(.roundedBorder)
                    .focused($focus, equals: .address)
                    .autocorrectionDisabled()
                    .textContentType(.URL)
                    #if os(iOS)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .submitLabel(.continue)
                    #endif
                    .onSubmit { Task { await look() } }
                    .accessibilityLabel(Text("Home address"))
            }
            bigButton("Continue", prominent: true) { await look() }
            Text("The address you open the web console at. A home is run by its owner; there is no MirrorSelf service to sign up for.")
                .font(.footnote).foregroundStyle(.secondary)
        }
    }

    private func look() async {
        await busy {
            let home = try HomeAddress(address)
            let methods = try await APIClient.methods(at: home)
            guard !methods.isEmpty else { throw APIError.unreachable("\(home) offers no way to sign in that this app knows. The app may need an update.") }
            found = Found(home: home, methods: methods)
            usesToken = !methods.contains(.google)
        }
    }

    // MARK: the ways in

    @ViewBuilder private func ways(_ found: Found) -> some View {
        // An address in pieces is hard to check, so large text gives it a line.
        let row = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline))
        row {
            Label { Text(found.home.description).fontWeight(.medium) } icon: { Image(systemName: found.home.isSecure ? "lock" : "desktopcomputer") }
            if !textSize.isAccessibilitySize { Spacer() }
            LinkButton("Change") {
                self.found = nil
                remote.message = nil
                error = nil
                token = ""
                focus = .address
            }
        }
        if found.methods.contains(.google) {
            bigButton("Continue with Google", prominent: !usesToken) {
                await busy { try await remote.signInWithGoogle(at: found.home, browser: browser) }
            }
            Text("Opens this home’s sign-in page in your browser. This app never sees your Google account’s password or a Google token.")
                .font(.footnote).foregroundStyle(.secondary)
        }
        if found.methods.contains(.apiToken) {
            if usesToken {
                tokenForm(found.home)
            } else {
                LinkButton("Use the API token instead") { usesToken = true; error = nil; focus = .token }
            }
        }
    }

    private func tokenForm(_ home: HomeAddress) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                Text("API token").font(.subheadline.weight(.semibold))
                SecureField("Paste the token", text: $token)
                    .textFieldStyle(.roundedBorder)
                    .focused($focus, equals: .token)
                    .onSubmit { Task { await enter(home) } }
                    .accessibilityLabel(Text("API token"))
            }
            bigButton("Sign in", prominent: true) { await enter(home) }
                .disabled(token.isEmpty)
            Text("It is in the file api.token of the home, on the computer that runs it. It is kept in this device’s Keychain.")
                .font(.footnote).foregroundStyle(.secondary)
        }
    }

    private func enter(_ home: HomeAddress) async {
        await busy {
            try await remote.signIn(withToken: token, at: home)
            token = ""
        }
    }

    // MARK: shared

    private func busy(_ f: () async throws -> Void) async {
        guard !busy else { return }
        busy = true
        error = nil
        defer { busy = false }
        do {
            try await f()
        } catch is CancellationError {
        } catch {
            self.error = error.localizedDescription
        }
    }

    @ViewBuilder private func bigButton(_ title: String, prominent: Bool, action: @escaping () async -> Void) -> some View {
        let button = Button { Task { await action() } } label: { Text(title).fontWeight(.semibold).frame(maxWidth: .infinity) }
            .controlSize(.large)
        if prominent { button.buttonStyle(.borderedProminent) } else { button.buttonStyle(.bordered) }
    }
}

/// The app icon's drawing (apps/apple/icon/draw-icon.swift), small.
public struct Logo: View {
    public init() {}

    public var body: some View {
        GeometryReader { g in
            let side = min(g.size.width, g.size.height), d = side * 0.56, gap = side * 0.05
            RoundedRectangle(cornerRadius: side * 0.225, style: .continuous)
                .fill(LinearGradient(colors: [Color(red: 0x2F / 255, green: 0x6F / 255, blue: 0xDE / 255),
                                              Color(red: 0x6C / 255, green: 0x5C / 255, blue: 0xE7 / 255)],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
                .overlay {
                    HStack(spacing: gap) {
                        half.fill(.white)
                        half.fill(.white.opacity(0.45)).scaleEffect(x: -1)
                    }
                    .frame(width: d + gap, height: d)
                }
                .frame(width: side, height: side)
        }
        .accessibilityHidden(true)
    }

    private var half: some Shape {
        UnevenRoundedRectangle(topLeadingRadius: .infinity, bottomLeadingRadius: .infinity)
    }
}
