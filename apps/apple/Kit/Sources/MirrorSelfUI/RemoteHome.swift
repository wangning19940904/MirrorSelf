import AuthenticationServices
import Foundation
import MirrorSelfKit
import Observation
import SwiftUI

/// A home at an address: remembers which, signs in to it and out of it.
@MainActor
@Observable
public final class RemoteHome {
    public enum State: Equatable {
        case signIn
        case open
    }

    public private(set) var state: State = .signIn
    public private(set) var home: HomeAddress?
    /// Why the sign-in screen is showing, or what went wrong on it.
    public internal(set) var message: String?

    private let hub: Hub
    private let tokens: any TokenStore
    private let defaults: UserDefaults
    /// `ios` or `macos`, and what to call this device in the list of sessions.
    let clientName: String
    let deviceName: String

    private static let addressKey = "homeAddress"

    public init(hub: Hub, client: String, device: String, tokens: any TokenStore = KeychainTokenStore(), defaults: UserDefaults = .standard) {
        self.hub = hub
        self.tokens = tokens
        self.defaults = defaults
        clientName = client
        deviceName = device
    }

    /// Opens the home of last time, if its token is still here. The home
    /// itself says whether the token still works: the first answer is 401 if not.
    public func restore() {
        guard state != .open else { return }
        hub.onSignInRequired = { [weak self] in self?.ended() }
        guard let text = defaults.string(forKey: Self.addressKey), let home = try? HomeAddress(text) else {
            // Keychain items outlive an iPhone app that was deleted.
            try? tokens.forgetAll()
            return
        }
        self.home = home
        do {
            if let token = try tokens.token(for: home) { open(home, token) }
        } catch {
            message = error.localizedDescription
        }
    }

    /// Another way of opening a home takes over; the token stays.
    public func leave() {
        state = .signIn
        message = nil
    }

    func accept(_ token: String, for home: HomeAddress) {
        message = nil
        if let old = self.home, old != home { try? tokens.forget(old) }
        self.home = home
        defaults.set(home.origin, forKey: Self.addressKey)
        do {
            try tokens.save(token, for: home)
        } catch {
            // Signed in all the same; only the next launch has to ask again.
            hubNotice = "You are signed in, but will have to sign in again next time. \(error.localizedDescription)"
        }
        open(home, token)
    }

    /// Shown on the Account screen.
    private(set) var hubNotice: String?

    private func open(_ home: HomeAddress, _ token: String) {
        hub.onSignInRequired = { [weak self] in self?.ended() }
        hub.open(APIClient(home: home, token: token))
        state = .open
    }

    /// The home answered 401.
    private func ended() {
        forget()
        message = "You are no longer signed in to this home. Sign in again."
    }

    private func forget() {
        if let home { try? tokens.forget(home) }
        hubNotice = nil
        hub.close()
        state = .signIn
    }

    /// Forgets the token whatever happens, and ends the session at the home
    /// if it can be reached.
    func signOut() async {
        let client = hub.client
        forget()
        message = nil
        do {
            try await client?.signOut()
        } catch {
            message = "Signed out on this device. The home could not be told, so its list still shows this session; end it there from another device. (\(error.localizedDescription))"
        }
    }

    // MARK: ways in

    func signInWithGoogle(at home: HomeAddress, browser: WebAuthenticationSession) async throws {
        let attempt = SignInAttempt(home: home)
        let callback: URL
        do {
            callback = try await browser.authenticate(using: attempt.startURL(client: clientName, device: deviceName),
                                                      callbackURLScheme: SignInAttempt.callbackScheme)
        } catch let e as ASWebAuthenticationSessionError where e.code == .canceledLogin {
            throw SignInError.cancelled
        }
        let code = try attempt.code(from: callback)
        accept(try await APIClient.redeem(code, for: attempt).token, for: home)
    }

    func signIn(withToken text: String, at home: HomeAddress) async throws {
        guard let token = Credential.apiToken(text) else { throw TokenProblem.notAccepted }
        do {
            try await APIClient(home: home, token: token).verify()
        } catch let e as APIError where e.status == 401 {
            throw TokenProblem.notAccepted
        } catch let e as APIError where e.status == 403 {
            throw TokenProblem.uploadOnly
        } catch let e as APIError where e.status == 429 {
            throw TokenProblem.tooMany
        }
        accept(token, for: home)
    }

    enum TokenProblem: LocalizedError {
        case notAccepted, uploadOnly, tooMany
        var errorDescription: String? {
            switch self {
            case .notAccepted: "That token was not accepted."
            case .uploadOnly: "That credential can only upload files. Use the API token."
            case .tooMany: "Too many wrong tokens. Wait a minute, then try again."
            }
        }
    }
}
