import XCTest
@testable import MirrorSelfKit

final class AddressTests: XCTestCase {
    private func problem(_ s: String, file: StaticString = #filePath, line: UInt = #line) -> HomeAddress.Problem? {
        do {
            let a = try HomeAddress(s)
            XCTFail("\(s) was accepted as \(a.origin)", file: file, line: line)
            return nil
        } catch { return error as? HomeAddress.Problem }
    }

    func testAcceptedAddresses() throws {
        let cases = [
            "https://home.example.com": "https://home.example.com",
            "  https://Home.Example.com/ \n": "https://home.example.com",
            "home.example.com": "https://home.example.com",
            "home.example.com:8443": "https://home.example.com:8443",
            "https://home.example.com:443": "https://home.example.com",
            // The console's own address, as copied from a browser.
            "https://home.example.com/#/labs": "https://home.example.com",
            "https://203.0.113.7": "https://203.0.113.7",
            "https://[2001:db8::1]:8443": "https://[2001:db8::1]:8443",
            "https://mac-mini": "https://mac-mini",
            "http://localhost:12500": "http://localhost:12500",
            "http://127.0.0.1:12500": "http://127.0.0.1:12500",
            "http://[::1]:12500": "http://[::1]:12500",
            "HTTP://LOCALHOST:12500": "http://localhost:12500",
            // This device itself: no certificate to be had.
            "localhost:12500": "http://localhost:12500",
            "127.0.0.1:12500": "http://127.0.0.1:12500",
        ]
        for (typed, origin) in cases { XCTAssertEqual(try HomeAddress(typed).origin, origin, typed) }
    }

    func testPlainHTTPIsForLoopbackOnly() {
        for s in ["http://home.example.com", "http://192.168.1.20:12500", "http://10.0.2.2:12500", "http://0.0.0.0:12500",
                  "http://127.0.0.1.example.com", "http://localhost.example.com", "http://127.0.0.2", "http://127.1",
                  "http://[::ffff:127.0.0.1]", "http://[::2]"] {
            XCTAssertEqual(problem(s), .notSecure, s)
        }
    }

    func testRefusedAddresses() {
        XCTAssertEqual(problem("  "), .empty)
        for s in ["ftp://home.example.com", "https://", "https:///x", "home example.com", "https://home.example.com\\@evil.example",
                  "https://home_1.example.com", "https://home%2eexample.com", "https://home.example.com:99999", "https://home.example.com:0",
                  "https://-home.example.com", "https://home..example.com", "https://home.example.com.", "javascript:alert(1)"] {
            XCTAssertEqual(problem(s), .unreadable, s)
        }
        XCTAssertEqual(problem("https://home.example.com@evil.example"), .account)
        XCTAssertEqual(problem("http://127.0.0.1:12500@evil.example"), .account)
        XCTAssertEqual(problem("https://example.com/mirror/"), .path("/mirror/"))
    }

    func testPathsFromDataStayUnderTheAPI() throws {
        let home = try HomeAddress("https://home.example.com")
        XCTAssertEqual(home.url(["v1", "metrics", "ms:a/../b?c#d", "series"])?.absoluteString,
                       "https://home.example.com/v1/metrics/ms%3Aa%2F..%2Fb%3Fc%23d/series")
        XCTAssertEqual(home.url(["v1", "search"], query: [("q", "c++ & 行程")])?.absoluteString,
                       "https://home.example.com/v1/search?q=c%2B%2B%20%26%20%E8%A1%8C%E7%A8%8B")
        XCTAssertNil(home.url(["v1", "raw", ".."]))
        XCTAssertNil(home.url(["v1", "raw", ""]))
    }
}
