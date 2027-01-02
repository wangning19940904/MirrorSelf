import Foundation

public enum SignInMethod: String, Sendable {
    case google
    case apiToken = "api_token"
}

/// What a sign-in gives back.
public struct NewSession: Equatable, Sendable {
    public let token: String
    public let email: String?

    init(_ r: JSON) throws {
        // It goes into a header: one line of printable ASCII, or nothing.
        guard let t = r["token"].string, t.hasPrefix("mss_"), t.count > 4, Credential.fitsHeader(t) else { throw APIError.unreadable }
        token = t
        email = r["email"].string
    }
}

public enum Credential {
    static func fitsHeader(_ s: String) -> Bool {
        !s.isEmpty && s.unicodeScalars.allSatisfy { $0.value > 0x20 && $0.value < 0x7F }
    }

    /// An API token as pasted. Nil if it cannot be one.
    public static func apiToken(_ text: String) -> String? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return fitsHeader(t) ? t : nil
    }
}

/// One entry of `GET /v1/auth/sessions`, or the caller's own.
public struct SessionInfo: Identifiable, Equatable, Sendable {
    public let id: String
    public let method: String
    public let email: String?
    public let client: String?
    public let device: String?
    public let createdAt: String?
    public let lastUsedAt: String?
    public let expiresAt: String?
    public let current: Bool

    init(_ r: JSON) {
        id = r["session_id"].string ?? ""
        method = r["method"].string ?? "google"
        email = r["email"].string
        client = r["client"].string
        device = r["device"].string
        createdAt = r["created_at"].string
        lastUsedAt = r["last_used_at"].string
        expiresAt = r["expires_at"].string
        current = r["current"].bool ?? false
    }

    public var deviceName: String {
        if let device, !device.trimmingCharacters(in: .whitespaces).isEmpty { return device }
        return clientName
    }

    public var clientName: String {
        switch client {
        case "web": "Web console"
        case "ios": "iPhone or iPad app"
        case "macos": "Mac app"
        case "android": "Android app"
        default: "Unknown device"
        }
    }
}

extension APIClient {
    /// How one can sign in to `home`. A server from before the contract
    /// answers 401 or 404 here; it takes the API token only.
    public static func methods(at home: HomeAddress, session: URLSession = privateSession) async throws -> [SignInMethod] {
        let client = APIClient(home: home, token: nil, session: session)
        do {
            return try methods(in: await client.get("auth", "config"))
        } catch let e as APIError where e.status == 401 || e.status == 404 {
            // Is it a home at all? The next thing sent there is the token.
            guard let health = try? await client.get("health"), health["ok"].bool == true else {
                throw APIError.unreachable("There is no MirrorSelf home at \(home).")
            }
            return [.apiToken]
        } catch APIError.unreadable {
            throw APIError.unreachable("There is no MirrorSelf home at \(home).")
        }
    }

    static func methods(in config: JSON) throws -> [SignInMethod] {
        guard case .array = config["methods"] else { throw APIError.unreadable }
        return config["methods"].strings.compactMap(SignInMethod.init(rawValue:))
    }

    /// Trades the one-time code for a session token.
    public static func redeem(_ code: String, for attempt: SignInAttempt, session: URLSession = privateSession) async throws -> NewSession {
        do {
            return try NewSession(await APIClient(home: attempt.home, token: nil, session: session)
                .post("auth", "token", body: ["code": code, "verifier": attempt.verifier]))
        } catch APIError.refused(_, let code?, _) where ["invalid_code", "not_allowed"].contains(code) {
            // not_allowed: the account lost access after Google's page.
            throw SignInError(code: code)
        }
    }

    /// Whether the home accepts this credential for reading. Asks for the list
    /// of metrics, which holds no personal data and leaves no audit entry.
    public func verify() async throws {
        _ = try await get("metrics")
    }

    /// Who is signed in; nil from a server that has no sessions yet.
    public func currentSession() async throws -> SessionInfo? {
        do { return SessionInfo(try await get("auth", "session")) } catch let e as APIError where e.status == 404 { return nil }
    }

    /// The signed-in devices; nil from a server that has no sessions yet.
    public func sessions() async throws -> [SessionInfo]? {
        do {
            return try await get("auth", "sessions")["sessions"].array.map(SessionInfo.init).filter { !$0.id.isEmpty }
        } catch let e as APIError where e.status == 404 { return nil }
    }

    /// Ends another device's session. One that is gone already counts as ended.
    public func endSession(_ id: String) async throws {
        do { _ = try await delete("auth", "sessions", id) } catch let e as APIError where e.status == 404 {}
    }

    /// Ends this device's session at the home. The API token has none.
    public func signOut() async throws {
        guard hasSession else { return }
        do { _ = try await post("auth", "sign-out") } catch APIError.signInRequired {}
    }
}
