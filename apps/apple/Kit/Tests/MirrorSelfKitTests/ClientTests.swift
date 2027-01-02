import Network
import XCTest
@testable import MirrorSelfKit

/// A web server of a few lines on a free loopback port: answers each request
/// with what `answer` says and remembers what it was asked.
private final class StubServer: @unchecked Sendable {
    struct Request { let line: String, headers: [String: String], body: Data }
    struct Answer { var status = 200; var headers: [String: String] = [:]; var body = "{}" }

    private let listener: NWListener
    private let queue = DispatchQueue(label: "stub")
    private let answer: @Sendable (Request) -> Answer
    private var seen: [Request] = []
    var requests: [Request] { queue.sync { seen } }
    let home: HomeAddress

    init(_ answer: @escaping @Sendable (Request) -> Answer) throws {
        self.answer = answer
        let p = NWParameters.tcp
        p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: p)
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        // Set below; connections come only after this initializer.
        nonisolated(unsafe) var handle: ((NWConnection) -> Void)?
        listener.newConnectionHandler = { handle?($0) }
        listener.start(queue: queue)
        guard ready.wait(timeout: .now() + 5) == .success, let port = listener.port else { throw URLError(.cannotConnectToHost) }
        home = try HomeAddress("http://127.0.0.1:\(port.rawValue)")
        handle = { [weak self] c in
            guard let self else { return }
            c.start(queue: self.queue)
            self.read(c, Data())
        }
    }

    deinit { listener.cancel() }

    private func read(_ c: NWConnection, _ before: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { [weak self] data, _, done, _ in
            guard let self else { return }
            let all = before + (data ?? Data())
            guard let end = all.range(of: Data("\r\n\r\n".utf8)) else { return done ? c.cancel() : self.read(c, all) }
            let lines = String(decoding: all[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
            let headers = Dictionary(lines.dropFirst().compactMap { l in
                l.firstIndex(of: ":").map { (l[..<$0].lowercased(), l[l.index(after: $0)...].trimmingCharacters(in: .whitespaces)) }
            }, uniquingKeysWith: { a, _ in a })
            let body = all[end.upperBound...]
            if body.count < Int(headers["content-length"] ?? "0") ?? 0, !done { return self.read(c, all) }
            let r = Request(line: lines[0], headers: headers, body: Data(body))
            self.seen.append(r)
            let a = self.answer(r)
            let extra = a.headers.map { "\($0): \($1)\r\n" }.joined()
            let out = "HTTP/1.1 \(a.status) X\r\nContent-Length: \(a.body.utf8.count)\r\nConnection: close\r\n\(extra)\r\n\(a.body)"
            c.send(content: Data(out.utf8), completion: .contentProcessed { _ in c.cancel() })
        }
    }
}

final class ClientTests: XCTestCase {
    private func error(_ f: () async throws -> some Any) async -> (any Error)? {
        do { _ = try await f(); return nil } catch { return error }
    }

    func testTheTokenTravelsInTheHeaderOnly() async throws {
        let s = try StubServer { _ in .init(body: #"{"items":[]}"#) }
        _ = try await APIClient(home: s.home, token: "mss_secret").get("metrics", "ms:steps", "series", query: ["from": "30d"])
        let r = try XCTUnwrap(s.requests.first)
        XCTAssertEqual(r.line, "GET /v1/metrics/ms%3Asteps/series?from=30d HTTP/1.1")
        XCTAssertEqual(r.headers["authorization"], "Bearer mss_secret")
        XCTAssertNil(r.headers["cookie"])
    }

    func testARedirectDoesNotCarryTheTokenAway() async throws {
        let elsewhere = try StubServer { _ in .init(body: #"{"ok":true}"#) }
        let target = elsewhere.home.origin
        let s = try StubServer { _ in .init(status: 302, headers: ["Location": "\(target)/v1/overview"]) }
        let e = await error { try await APIClient(home: s.home, token: "mss_secret").get("overview") }
        XCTAssertEqual(e as? APIError, .redirected(s.home.description))
        XCTAssertTrue(elsewhere.requests.isEmpty)
    }

    func testCookiesAreNotKept() async throws {
        let s = try StubServer { _ in .init(headers: ["Set-Cookie": "a=b; Path=/", "Cache-Control": "max-age=3600"]) }
        let c = APIClient(home: s.home, token: "t")
        _ = try await c.get("overview")
        _ = try await c.get("overview")
        XCTAssertEqual(s.requests.count, 2, "the second answer came from a cache")
        XCTAssertNil(s.requests[1].headers["cookie"])
        XCTAssertNil(APIClient.privateSession.configuration.urlCache)
    }

    func testRefusals() async throws {
        let s = try StubServer { r in
            switch r.line.split(separator: " ")[1] {
            case "/v1/a": .init(status: 401, body: #"{"error":"sign in","code":"sign_in_required"}"#)
            case "/v1/b": .init(status: 429, headers: ["Retry-After": "7"])
            case "/v1/c": .init(status: 404, body: #"{"error":"no such thing","code":"not_found"}"#)
            case "/v1/d": .init(status: 502, body: "<html>")
            default: .init(body: "<html>")
            }
        }
        let c = APIClient(home: s.home, token: "t")
        let a = await error { try await c.get("a") } as? APIError, b = await error { try await c.get("b") } as? APIError
        let n = await error { try await c.get("c") } as? APIError, d = await error { try await c.get("d") } as? APIError
        let h = await error { try await c.get("e") } as? APIError
        XCTAssertEqual(a, .signInRequired)
        XCTAssertEqual(b, .tooMany(7))
        XCTAssertEqual(b?.errorDescription, "Too many tries. Wait 7 seconds, then try again.")
        XCTAssertEqual(n, .refused(status: 404, code: "not_found", message: "no such thing"))
        XCTAssertEqual(n?.errorDescription, "No such thing")
        XCTAssertEqual(d?.status, 502)
        XCTAssertEqual(h, .unreadable)
    }

    func testWaysToSignIn() async throws {
        let new = try StubServer { _ in .init(body: #"{"version":1,"methods":["google","api_token"]}"#) }
        let fromNew = try await APIClient.methods(at: new.home)
        XCTAssertEqual(fromNew, [.google, .apiToken])
        for status in [401, 404] {
            let old = try StubServer { $0.line.contains("/v1/health") ? .init(body: #"{"ok":true}"#) : .init(status: status) }
            let fromOld = try await APIClient.methods(at: old.home)
            XCTAssertEqual(fromOld, [.apiToken])
            XCTAssertTrue(old.requests.allSatisfy { $0.headers["authorization"] == nil })
        }
        // Some other web site: the token must not be asked for.
        let other = try StubServer { _ in .init(status: 404) }
        let page = try StubServer { _ in .init(body: "<html>") }
        for home in [other.home, page.home] {
            let e = await error { try await APIClient.methods(at: home) }
            XCTAssertEqual(e?.localizedDescription, "There is no MirrorSelf home at \(home).")
        }
    }

    func testRedeemingACode() async throws {
        let s = try StubServer { _ in .init(body: #"{"token":"mss_new","session_id":"s","email":"owner@example.com"}"#) }
        let attempt = SignInAttempt(home: s.home)
        let got = try await APIClient.redeem("c0de", for: attempt)
        XCTAssertEqual(got.token, "mss_new")
        let r = try XCTUnwrap(s.requests.first)
        XCTAssertEqual(r.line, "POST /v1/auth/token HTTP/1.1")
        XCTAssertNil(r.headers["authorization"])
        XCTAssertEqual(r.headers["content-type"], "application/json")
        XCTAssertEqual(try JSON(data: r.body), .object(["code": .string("c0de"), "verifier": .string(attempt.verifier)]))

        let used = try StubServer { _ in .init(status: 400, body: #"{"error":"no","code":"invalid_code"}"#) }
        let e = await error { try await APIClient.redeem("c0de", for: SignInAttempt(home: used.home)) }
        XCTAssertEqual(e as? SignInError, .invalidCode)
        let busy = try StubServer { _ in .init(status: 429, headers: ["Retry-After": "30"]) }
        let wait = await error { try await APIClient.redeem("c0de", for: SignInAttempt(home: busy.home)) }
        XCTAssertEqual(wait as? APIError, .tooMany(30))
    }

    func testSessions() async throws {
        let s = try StubServer { r in
            switch r.line {
            case "GET /v1/auth/session HTTP/1.1": .init(body: #"{"method":"google","session_id":"a","device":"Mac"}"#)
            case "GET /v1/auth/sessions HTTP/1.1": .init(body: #"{"sessions":[{"session_id":"a","current":true},{"session_id":"b"},{"device":"no id"}]}"#)
            case "DELETE /v1/auth/sessions/b%2Fc HTTP/1.1": .init(body: #"{"ended":true}"#)
            case "POST /v1/auth/sign-out HTTP/1.1": .init(body: #"{"ended":true}"#)
            default: .init(status: 404, body: #"{"error":"none"}"#)
            }
        }
        let c = APIClient(home: s.home, token: "mss_t")
        let me = try await c.currentSession(), all = try await c.sessions()
        XCTAssertEqual(me?.deviceName, "Mac")
        XCTAssertEqual(all?.map(\.id), ["a", "b"])
        try await c.endSession("b/c")
        try await c.endSession("gone already")
        try await c.signOut()
        XCTAssertEqual(s.requests.last?.line, "POST /v1/auth/sign-out HTTP/1.1")
        // The API token has no session, so there is nothing to end.
        let before = s.requests.count
        try await APIClient(home: s.home, token: "the-api-token").signOut()
        XCTAssertEqual(s.requests.count, before)
    }

    func testAServerWithoutSessions() async throws {
        let s = try StubServer { _ in .init(status: 404, body: "") }
        let c = APIClient(home: s.home, token: "t")
        let me = try await c.currentSession(), all = try await c.sessions()
        XCTAssertNil(me)
        XCTAssertNil(all)
    }

    func testUploadAndOriginal() async throws {
        let s = try StubServer { r in
            r.line.hasPrefix("POST /v1/upload ") ? .init(status: 201, body: #"{"created":true}"#)
                : .init(headers: ["Content-Type": "application/pdf", "Content-Disposition": #"attachment; filename="../a.pdf""#], body: "%PDF")
        }
        let c = APIClient(home: s.home, token: "t")
        let sent = try await c.upload(data: Data([0, 1, 2, 255]), name: "照片 1.jpg")
        XCTAssertEqual(sent, UploadOutcome(.object(["created": .bool(true)])))
        XCTAssertEqual(s.requests[0].headers["x-file-name"], "%E7%85%A7%E7%89%87%201.jpg")
        XCTAssertEqual(s.requests[0].body, Data([0, 1, 2, 255]))
        let file = try await c.original("abc", suggestedName: nil)
        XCTAssertEqual(file.name, "-a.pdf")
        XCTAssertEqual(file.data, Data("%PDF".utf8))
    }

    func testAnUnreachableHome() async throws {
        let gone = try { try StubServer { _ in .init() }.home }()
        let e = await error { try await APIClient(home: gone, token: "t").get("overview") }
        XCTAssertEqual(e?.localizedDescription, "Could not reach \(gone).")
    }
}
