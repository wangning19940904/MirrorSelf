import XCTest
@testable import MirrorSelfKit

final class SignInTests: XCTestCase {
    private let home = try! HomeAddress("https://home.example.com")

    func testChallengeIsTheOneFromTheStandard() {
        // RFC 7636, appendix B.
        let a = SignInAttempt(home: home, verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", state: "s")
        XCTAssertEqual(a.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
    }

    func testEveryAttemptIsNewAndFitsTheContract() {
        let all = (0..<50).map { _ in SignInAttempt(home: home) }
        XCTAssertEqual(Set(all.map(\.verifier)).count, 50)
        XCTAssertEqual(Set(all.map(\.state)).count, 50)
        for a in all {
            XCTAssertNotEqual(a.verifier, a.state)
            XCTAssertNotNil(a.verifier.range(of: "^[A-Za-z0-9._~-]{43,128}$", options: .regularExpression))
            XCTAssertNotNil(a.state.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression))
            XCTAssertNotNil(a.challenge.range(of: "^[A-Za-z0-9_-]{43}$", options: .regularExpression))
        }
    }

    func testStartAddress() throws {
        let a = SignInAttempt(home: home, verifier: "v", state: "abc")
        let url = a.startURL(client: "ios", device: "Ada’s iPhone + case\n" + String(repeating: "x", count: 80))
        let c = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        XCTAssertEqual(url.absoluteString.hasPrefix("https://home.example.com/auth/google/start?"), true)
        let q = Dictionary(uniqueKeysWithValues: (c.queryItems ?? []).map { ($0.name, $0.value ?? "") })
        XCTAssertEqual(q["client"], "ios")
        XCTAssertEqual(q["challenge"], a.challenge)
        XCTAssertEqual(q["state"], "abc")
        XCTAssertEqual(q["device"]?.unicodeScalars.count, 64)
        XCTAssertEqual(q["device"]?.hasPrefix("Ada’s iPhone + casexxx"), true)
        XCTAssertFalse(url.absoluteString.contains("+"), "a server reads a plus sign as a space")
        // The verifier never leaves the app before the code is traded.
        XCTAssertFalse(url.absoluteString.contains("verifier"))
    }

    private func outcome(_ url: String) -> Result<String, SignInError> {
        let a = SignInAttempt(home: home, verifier: "v", state: "right")
        do { return .success(try a.code(from: URL(string: url)!)) } catch { return .failure(error as! SignInError) }
    }

    func testCallback() {
        XCTAssertEqual(outcome("app.mirrorself:/signed-in?code=c0de&state=right"), .success("c0de"))
        XCTAssertEqual(outcome("APP.mirrorself:/signed-in?state=right&code=c0de"), .success("c0de"))
        XCTAssertEqual(outcome("app.mirrorself:/signed-in?code=a%2Bb&state=right"), .success("a+b"))
    }

    func testAnAnswerToAnotherAttemptIsNotUsed() {
        for s in ["app.mirrorself:/signed-in?code=c0de&state=wrong", "app.mirrorself:/signed-in?code=c0de",
                  "app.mirrorself:/signed-in?code=c0de&state=", "app.mirrorself:/signed-in?code=c0de&state=Right",
                  "app.mirrorself:/signed-in?error=not_allowed&state=wrong"] {
            XCTAssertEqual(outcome(s), .failure(.wrongState), s)
        }
    }

    func testMalformedCallbacks() {
        for s in ["app.mirrorself:/signed-in?state=right", "app.mirrorself:/signed-in?code=&state=right",
                  "app.mirrorself:/other?code=c&state=right", "app.mirrorself://signed-in?code=c&state=right",
                  "app.mirrorself://evil.example/signed-in?code=c&state=right", "https://home.example.com/signed-in?code=c&state=right",
                  "app.mirrorself:/signed-in?code=a&code=b&state=right", "app.mirrorself:/signed-in?code=a&state=right&state=wrong",
                  "app.mirrorself:/signed-in"] {
            let r = outcome(s)
            XCTAssertTrue(r == .failure(.unexpectedAnswer) || r == .failure(.wrongState), "\(s): \(r)")
        }
    }

    func testErrorCodes() {
        let codes: [String: SignInError] = ["cancelled": .cancelled, "not_allowed": .notAllowed, "expired": .expired, "google_failed": .googleFailed]
        for (code, error) in codes {
            XCTAssertEqual(outcome("app.mirrorself:/signed-in?error=\(code)&state=right"), .failure(error))
            XCTAssertNotNil(error.errorDescription)
        }
        // An error wins over a code, and a strange one is cut down to size.
        XCTAssertEqual(outcome("app.mirrorself:/signed-in?error=expired&code=c&state=right"), .failure(.expired))
        XCTAssertEqual(outcome("app.mirrorself:/signed-in?error=%3Cb%3Enew_thing%0A&state=right"), .failure(.other("bnew_thing")))
    }

    func testTokenResponse() throws {
        let ok = try NewSession(JSON(data: Data(#"{"token":"mss_abc","session_id":"s1","email":"owner@example.com","device":"d","expires_at":"2027-02-01T00:00:00Z","new":1}"#.utf8)))
        XCTAssertEqual(ok.token, "mss_abc")
        XCTAssertEqual(ok.email, "owner@example.com")
        for bad in [#"{}"#, #"{"token":""}"#, #"{"token":"mss_"}"#, #"{"token":"abc"}"#, #"{"token":"mss_a\r\nX: y"}"#, #"{"token":5}"#, "[]"] {
            XCTAssertThrowsError(try NewSession(JSON(data: Data(bad.utf8))), bad)
        }
    }

    func testPastedToken() {
        XCTAssertEqual(Credential.apiToken(" ms_abc\n"), "ms_abc")
        for bad in ["", " \n", "a b", "a\nb", "tök"] { XCTAssertNil(Credential.apiToken(bad), bad) }
    }

    func testMethods() throws {
        func methods(_ s: String) throws -> [SignInMethod] { try APIClient.methods(in: JSON(data: Data(s.utf8))) }
        XCTAssertEqual(try methods(#"{"version":1,"methods":["google","api_token"]}"#), [.google, .apiToken])
        XCTAssertEqual(try methods(#"{"version":2,"methods":["passkey","api_token"]}"#), [.apiToken])
        XCTAssertThrowsError(try methods(#"{"ok":true}"#))
    }

    func testSessionInfo() throws {
        let s = SessionInfo(try JSON(data: Data(#"{"method":"google","session_id":"s1","email":"owner@example.com","client":"android","device":" ","created_at":"2027-01-01T00:00:00Z","current":true}"#.utf8)))
        XCTAssertEqual(s.deviceName, "Android app")
        XCTAssertTrue(s.current)
        XCTAssertNil(s.lastUsedAt)
    }
}
