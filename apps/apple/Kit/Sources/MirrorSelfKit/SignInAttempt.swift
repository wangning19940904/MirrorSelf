import CryptoKit
import Foundation

/// One try at signing in with Google through the home (docs/apps-plan.md).
///
/// The home is the Google client; the app only opens the home's own page in
/// the system browser and gets a code back. PKCE ties that code to this app:
/// another app that also answers to `app.mirrorself` has no verifier for it.
/// `state` ties the answer to this try. Both are new every time.
public struct SignInAttempt: Sendable {
    public static let callbackScheme = "app.mirrorself"
    static let callbackPath = "/signed-in"

    public let home: HomeAddress
    public let verifier: String
    public let challenge: String
    public let state: String

    public init(home: HomeAddress) {
        self.init(home: home, verifier: Self.random(), state: Self.random())
    }

    init(home: HomeAddress, verifier: String, state: String) {
        self.home = home
        self.verifier = verifier
        self.state = state
        challenge = Self.base64url(Data(SHA256.hash(data: Data(verifier.utf8))))
    }

    /// 32 random bytes as 43 characters of `[A-Za-z0-9_-]`.
    private static func random() -> String {
        // SymmetricKey draws from the system's cryptographic generator.
        SymmetricKey(size: .bits256).withUnsafeBytes { base64url(Data($0)) }
    }

    static func base64url(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    /// The page to open in the system browser.
    public func startURL(client: String, device: String) -> URL {
        // At most 64 characters, counted the strict way.
        let name = String(String.UnicodeScalarView(device.unicodeScalars.filter { $0.value >= 0x20 && $0.value != 0x7F }.prefix(64)))
        return home.url(["auth", "google", "start"], query: [
            ("client", client), ("challenge", challenge), ("state", state), ("device", name),
        ])!
    }

    /// The one-time code from the address the browser came back with.
    public func code(from callback: URL) throws -> String {
        guard let c = URLComponents(url: callback, resolvingAgainstBaseURL: false),
              c.scheme?.lowercased() == Self.callbackScheme,
              (c.host ?? "").isEmpty, c.path == Self.callbackPath else { throw SignInError.unexpectedAnswer }
        var q: [String: String] = [:]
        for item in c.queryItems ?? [] {
            // A name given twice could be read two ways.
            guard q[item.name] == nil else { throw SignInError.unexpectedAnswer }
            q[item.name] = item.value ?? ""
        }
        // First of all: is this an answer to this try? Until then not even an
        // error in it means anything.
        guard q["state"] == state else { throw SignInError.wrongState }
        if let code = q["error"] { throw SignInError(code: code) }
        guard let code = q["code"], !code.isEmpty else { throw SignInError.unexpectedAnswer }
        return code
    }
}

public enum SignInError: LocalizedError, Equatable {
    case cancelled, notAllowed, expired, googleFailed
    /// A code this version does not know.
    case other(String)
    case wrongState, unexpectedAnswer
    /// The home no longer accepts the one-time code.
    case invalidCode

    /// The stable codes of the contract.
    init(code: String) {
        switch code {
        case "cancelled": self = .cancelled
        case "not_allowed": self = .notAllowed
        case "expired": self = .expired
        case "google_failed": self = .googleFailed
        case "invalid_code": self = .invalidCode
        default:
            self = .other(String(code.filter { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_") }.prefix(40)))
        }
    }

    public var errorDescription: String? {
        switch self {
        case .cancelled: "Sign-in was cancelled."
        case .notAllowed: "That Google account may not open this home. Its owner decides which addresses may (allowed_emails in mirrorself.toml)."
        case .expired: "That sign-in took too long. Try again."
        case .googleFailed: "The home could not complete the sign-in with Google. Try again."
        case .other(let code): "The home refused the sign-in\(code.isEmpty ? "" : " (\(code))")."
        case .wrongState: "The answer was not for this sign-in, so it was not used. Try again."
        case .unexpectedAnswer: "The home sent back something this app does not understand."
        case .invalidCode: "That sign-in was used already or took too long. Try again."
        }
    }
}
