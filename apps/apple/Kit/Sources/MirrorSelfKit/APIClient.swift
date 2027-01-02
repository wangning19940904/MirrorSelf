import Foundation

/// The REST API of one home, with one credential.
///
/// Nothing it receives is written to disk: no cache, no cookies, no stored
/// credentials. Redirects are not followed, so the token stays with the
/// address it was given for.
public final class APIClient: Sendable {
    public let home: HomeAddress
    private let token: String?
    private let session: URLSession

    /// `token` is the API token or a session token; nil for the few routes
    /// that need none.
    public init(home: HomeAddress, token: String?, session: URLSession = APIClient.privateSession) {
        self.home = home
        self.token = token
        self.session = session
    }

    public static let privateSession = URLSession(configuration: privateConfiguration, delegate: NoRedirects(), delegateQueue: nil)

    static var privateConfiguration: URLSessionConfiguration {
        let c = URLSessionConfiguration.ephemeral
        c.urlCache = nil
        c.requestCachePolicy = .reloadIgnoringLocalCacheData
        c.httpCookieStorage = nil
        c.httpShouldSetCookies = false
        c.urlCredentialStorage = nil
        c.timeoutIntervalForRequest = 30
        return c
    }

    private final class NoRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
            completionHandler(nil)
        }
    }

    /// Whether the token came from a sign-in, and so has a session to end.
    public var hasSession: Bool { token?.hasPrefix("mss_") ?? false }

    // MARK: requests

    /// `path` is given in parts because some come from data: each is encoded.
    public func get(_ path: String..., query: [String: String] = [:]) async throws -> JSON {
        try Self.read(await send("GET", path, query: query.sorted { $0.key < $1.key }.map { ($0.key, $0.value) }).data)
    }

    public func post(_ path: String..., body: [String: any Sendable]? = nil) async throws -> JSON {
        try Self.read(await send("POST", path, body: body.map { try JSONSerialization.data(withJSONObject: $0) }, type: "application/json").data)
    }

    public func delete(_ path: String...) async throws -> JSON {
        try Self.read(await send("DELETE", path).data)
    }

    private static func read(_ data: Data) throws -> JSON {
        do { return try JSON(data: data) } catch { throw APIError.unreadable }
    }

    public struct Original: Sendable {
        public let data: Data
        public let name: String
        public let mime: String
    }

    /// The original file, decrypted by the home, kept in memory only.
    public func original(_ rawId: String, suggestedName: String?) async throws -> Original {
        let (data, http) = try await send("GET", ["raw", rawId])
        let mime = http.value(forHTTPHeaderField: "Content-Type") ?? "application/octet-stream"
        let sent = FileName.fromDisposition(http.value(forHTTPHeaderField: "Content-Disposition"))
        return Original(data: data, name: FileName.safe(sent ?? suggestedName, mime: mime), mime: mime)
    }

    /// Sends a file to be stored and processed, straight from where it is.
    public func upload(file: URL, name: String) async throws -> UploadOutcome {
        let (data, response) = try await attempt { try await session.upload(for: uploadRequest(name), fromFile: file) }
        return UploadOutcome(try Self.read(check(data, response).data))
    }

    public func upload(data: Data, name: String) async throws -> UploadOutcome {
        let (data, response) = try await attempt { try await session.upload(for: uploadRequest(name), from: data) }
        return UploadOutcome(try Self.read(check(data, response).data))
    }

    private func uploadRequest(_ name: String) throws -> URLRequest {
        var req = try request("POST", ["upload"])
        req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        req.setValue(FileName.header(name), forHTTPHeaderField: "x-file-name")
        // The home reads the file before it answers; a big Health export
        // takes minutes.
        req.timeoutInterval = 15 * 60
        return req
    }

    private func request(_ method: String, _ path: [String], query: [(String, String)] = []) throws -> URLRequest {
        guard let url = home.url(["v1"] + path, query: query) else { throw APIError.unreadable }
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        return req
    }

    private func send(_ method: String, _ path: [String], query: [(String, String)] = [], body: Data? = nil,
                      type: String? = nil) async throws -> (data: Data, http: HTTPURLResponse) {
        var req = try request(method, path, query: query)
        if let body {
            req.httpBody = body
            req.setValue(type, forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await attempt { [req] in try await session.data(for: req) }
        return try check(data, response)
    }

    private func attempt(_ f: () async throws -> (Data, URLResponse)) async throws -> (Data, URLResponse) {
        do {
            return try await f()
        } catch let e as URLError {
            if e.code == .cancelled { throw CancellationError() }
            throw APIError.unreachable(APIError.reason(e.code, home))
        }
    }

    private func check(_ data: Data, _ response: URLResponse) throws -> (data: Data, http: HTTPURLResponse) {
        guard let http = response as? HTTPURLResponse else { throw APIError.unreadable }
        if let error = APIError(status: http.statusCode, retryAfter: http.value(forHTTPHeaderField: "Retry-After"), body: data, home: home) {
            throw error
        }
        return (data, http)
    }
}

public enum APIError: LocalizedError, Equatable {
    /// 401: the credential is not, or no longer, accepted.
    case signInRequired
    /// 429, with the seconds to wait.
    case tooMany(Int?)
    /// Any other refusal, with the home's own sentence and stable code.
    case refused(status: Int, code: String?, message: String)
    /// Something in front of the home sent the request elsewhere.
    case redirected(String)
    case unreachable(String)
    case unreadable

    init?(status: Int, retryAfter: String?, body: Data, home: HomeAddress) {
        switch status {
        case 200..<300: return nil
        case 300..<400: self = .redirected(home.description)
        case 401: self = .signInRequired
        case 429: self = .tooMany(retryAfter.flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }.flatMap { $0 >= 0 ? $0 : nil })
        default:
            let json = (try? JSON(data: body)) ?? .null
            let fallback = status == 413 ? "The file is too large to send this way." : "The home answered with an error (HTTP \(status))."
            self = .refused(status: status, code: json["code"].string, message: json["error"].string ?? fallback)
        }
    }

    public var status: Int? {
        switch self {
        case .signInRequired: 401
        case .tooMany: 429
        case .refused(let status, _, _): status
        default: nil
        }
    }

    public var errorDescription: String? {
        switch self {
        case .signInRequired: "Sign in again to go on."
        case .tooMany(let seconds): "Too many tries. Wait \(seconds.map { Fmt.count(max($0, 1), "second") } ?? "a minute"), then try again."
        case .refused(_, _, let message): message.prefix(1).uppercased() + message.dropFirst()
        case .redirected(let home): "\(home) sends this app to another page, probably a sign-in in front of the home. The app cannot pass it."
        case .unreachable(let reason): reason
        case .unreadable: "The home sent back something this app does not understand."
        }
    }

    static func reason(_ code: URLError.Code, _ home: HomeAddress) -> String {
        switch code {
        case .notConnectedToInternet, .dataNotAllowed: "This device is offline."
        case .timedOut: "\(home) did not answer in time."
        case .cannotFindHost, .dnsLookupFailed: "There is no \(home) to be found. Check the address."
        case .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid:
            "\(home) has no valid certificate, so the connection was not made."
        default: "Could not reach \(home)."
        }
    }
}

/// What became of a file, in the console's words.
public struct UploadOutcome: Equatable, Sendable {
    public let text: String
    public let ok: Bool

    public init(_ r: JSON) {
        var parts = [r["created"].bool == true ? "stored" : "already here"]
        let seen = r["recognition"]
        if seen["recognised"].bool == true {
            if seen["as"].string == "imaging_study" {
                parts.append("an imaging study")
            } else {
                parts.append("a checkup report with \(Fmt.count(seen["results"].int ?? 0, "value"))")
                if let n = seen["pending_review"].int, n > 0 { parts.append("\(n) more to review") }
            }
        }
        let problem = r["errors"][0]
        ok = problem.isNull
        let trouble = problem["error"].string ?? problem["status"].string ?? "a problem"
        text = parts.joined(separator: ", ") + (ok ? "" : "; processing reported: \(trouble)")
    }
}

public enum FileName {
    /// For `x-file-name`: percent-encoded UTF-8, at most 255 characters.
    static func header(_ name: String) -> String {
        let clean = String(name.precomposedStringWithCanonicalMapping.prefix(255))
        return HomeAddress.encode(clean.isEmpty ? "file" : clean)
    }

    static func fromDisposition(_ header: String?) -> String? {
        guard let header, let start = header.range(of: "filename=\"") else { return nil }
        let rest = header[start.upperBound...]
        guard let end = rest.firstIndex(of: "\"") else { return nil }
        return String(rest[..<end])
    }

    private static let extensions = ["application/pdf": "pdf", "image/jpeg": "jpg", "image/png": "png", "image/heic": "heic",
                                     "image/webp": "webp", "image/gif": "gif", "image/tiff": "tiff", "text/plain": "txt",
                                     "text/markdown": "md", "text/csv": "csv", "application/json": "json", "application/zip": "zip"]

    /// A name to offer when saving. It comes from an imported file, so it is
    /// never a path and never hidden; a report's title gets its type's ending.
    static func safe(_ name: String?, mime: String) -> String {
        var s = String(String.UnicodeScalarView((name ?? "").unicodeScalars.map { c in
            c == "/" || c == ":" || c == "\\" || CharacterSet.controlCharacters.contains(c) ? "-" : c
        })).trimmingCharacters(in: .whitespaces)
        while s.hasPrefix(".") { s.removeFirst() }
        if s.isEmpty { s = "original" }
        let type = mime.split(separator: ";").first.map { $0.trimmingCharacters(in: .whitespaces).lowercased() } ?? ""
        let ending = (s as NSString).pathExtension
        if let ext = extensions[type], ending.isEmpty || ending.contains(" ") || ending.count > 5 { s += ".\(ext)" }
        return s
    }
}
