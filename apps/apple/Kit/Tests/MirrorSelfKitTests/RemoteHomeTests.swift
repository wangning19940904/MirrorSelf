import XCTest
@testable import MirrorSelfKit
@testable import MirrorSelfUI

/// When a token is kept, and when it is forgotten.
@MainActor
final class RemoteHomeTests: XCTestCase {
    private final class MemoryTokens: TokenStore, @unchecked Sendable {
        var kept: [String: String] = [:]
        var refuses = false
        func token(for home: HomeAddress) throws -> String? { kept[home.origin] }
        func save(_ token: String, for home: HomeAddress) throws {
            if refuses { throw KeychainTokenStore.Failure(status: errSecInteractionNotAllowed) }
            kept[home.origin] = token
        }
        func forget(_ home: HomeAddress) throws { kept[home.origin] = nil }
        func forgetAll() throws { kept = [:] }
    }

    private let suite = "app.mirrorself.tests.\(UUID().uuidString)"
    private lazy var defaults = UserDefaults(suiteName: suite)!
    private let tokens = MemoryTokens()
    private let hub = Hub()

    override func tearDown() async throws { defaults.removePersistentDomain(forName: suite) }

    private func remote() -> RemoteHome { RemoteHome(hub: hub, client: "ios", device: "Test", tokens: tokens, defaults: defaults) }

    func testTheNextLaunchIsSignedInAndPreferencesHoldOnlyTheAddress() throws {
        let home = try HomeAddress("https://home.example.com")
        remote().accept("mss_secret", for: home)
        XCTAssertEqual(defaults.persistentDomain(forName: suite) as? [String: String], ["homeAddress": "https://home.example.com"])
        hub.close()
        let next = remote()
        next.restore()
        XCTAssertEqual(next.state, .open)
        XCTAssertEqual(hub.client?.home, home)
    }

    func testAnEndedSessionIsForgottenAndTheScreenSaysSo() async throws {
        let server = try StubServer { _ in .init(status: 401, body: #"{"error":"Sign in","code":"sign_in_required"}"#) }
        let r = remote()
        r.accept("mss_secret", for: server.home)
        do {
            _ = try await hub.get("overview")
            XCTFail("401 is no answer")
        } catch is CancellationError {}
        XCTAssertEqual(r.state, .signIn)
        XCTAssertNil(hub.client)
        XCTAssertEqual(tokens.kept, [:])
        XCTAssertTrue(r.message?.contains("no longer signed in") == true)
        XCTAssertEqual(r.home, server.home, "the address stays filled in")
    }

    func testSigningOutForgetsTheTokenEvenWhenTheHomeIsAway() async throws {
        // Nothing listens on the discard port.
        let home = try HomeAddress("http://127.0.0.1:9")
        let r = remote()
        r.accept("mss_secret", for: home)
        await r.signOut()
        XCTAssertEqual(tokens.kept, [:])
        XCTAssertEqual(r.state, .signIn)
        XCTAssertTrue(r.message?.contains("could not be told") == true)
    }

    func testAnotherHomeDoesNotLeaveTheOldTokenBehind() throws {
        let r = remote()
        r.accept("mss_one", for: try HomeAddress("https://one.example.com"))
        r.accept("mss_two", for: try HomeAddress("https://two.example.com"))
        XCTAssertEqual(tokens.kept, ["https://two.example.com": "mss_two"])
    }

    func testAKeychainThatRefusesDoesNotStopTheSignIn() throws {
        tokens.refuses = true
        let r = remote()
        r.accept("mss_secret", for: try HomeAddress("https://home.example.com"))
        XCTAssertEqual(r.state, .open)
        XCTAssertNotNil(r.hubNotice)
    }

    func testAFreshInstallDropsWhatAnEarlierOneLeftInTheKeychain() {
        tokens.kept = ["https://old.example.com": "mss_old"]
        remote().restore()
        XCTAssertEqual(tokens.kept, [:])
    }
}
