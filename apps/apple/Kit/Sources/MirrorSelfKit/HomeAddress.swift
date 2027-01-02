import Foundation

/// Where a home is: a scheme, a host and a port, and nothing else.
///
/// `https://` only. Plain HTTP would send the token in the clear, so it is
/// accepted for this device's own loopback names and nowhere else.
public struct HomeAddress: Hashable, Sendable, CustomStringConvertible {
    /// For example `https://home.example.com` or `http://127.0.0.1:12500`.
    public let origin: String
    public let host: String
    public let port: Int?
    public let isSecure: Bool

    static let loopback: Set<String> = ["localhost", "127.0.0.1", "[::1]"]

    public enum Problem: LocalizedError, Equatable {
        case empty, unreadable, notSecure, account, path(String)

        public var errorDescription: String? {
            switch self {
            case .empty: "Enter your home’s address, such as https://home.example.com."
            case .unreadable: "That is not an address. It looks like https://home.example.com."
            case .notSecure: "The address must start with https://. Without it, anyone on the way could read your data."
            case .account: "Leave out the part before the @."
            case .path(let p): "A home is at the top of its address: leave out “\(p)”."
            }
        }
    }

    /// Reads what somebody typed or pasted. The scheme may be left out, and
    /// the console's own `/#/…` is ignored.
    public init(_ text: String) throws {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { throw Problem.empty }
        guard text.unicodeScalars.allSatisfy({ $0.value > 0x20 && $0.value != 0x7F && $0 != "\\" }) else { throw Problem.unreadable }

        let withScheme: String
        if text.contains("://") {
            withScheme = text
        } else if let host = Self.parts("http://" + text)?.host, Self.loopback.contains(host) {
            withScheme = "http://" + text
        } else {
            withScheme = "https://" + text
        }
        guard let p = Self.parts(withScheme) else { throw Problem.unreadable }
        guard !p.hasAccount else { throw Problem.account }
        switch p.scheme {
        case "https": isSecure = true
        case "http":
            guard Self.loopback.contains(p.host) else { throw Problem.notSecure }
            isSecure = false
        default: throw Problem.unreadable
        }
        guard p.path.isEmpty || p.path == "/" else { throw Problem.path(p.path) }
        host = p.host
        port = p.port == (isSecure ? 443 : 80) ? nil : p.port
        origin = "\(p.scheme)://\(p.host)\(port.map { ":\($0)" } ?? "")"
    }

    private struct Parts {
        let scheme: String, host: String, port: Int?, path: String, hasAccount: Bool
    }

    private static func parts(_ s: String) -> Parts? {
        guard let c = URLComponents(string: s), let scheme = c.scheme?.lowercased(),
              var host = c.encodedHost?.lowercased(), !host.isEmpty else { return nil }
        if host.contains(":"), !host.hasPrefix("[") { host = "[\(host)]" }
        // What is left must be a plain name, an IPv4 address or [IPv6]: no
        // percent signs, no zone, nothing a resolver could read differently.
        let name = #"^([a-z0-9]([a-z0-9-]*[a-z0-9])?)(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)*$"#
        let ipv6 = #"^\[[0-9a-f:.]+\]$"#
        guard host.range(of: name, options: .regularExpression) != nil
            || host.range(of: ipv6, options: .regularExpression) != nil else { return nil }
        if let port = c.port, !(1...65535).contains(port) { return nil }
        return Parts(scheme: scheme, host: host, port: c.port, path: c.percentEncodedPath,
                     hasAccount: c.user != nil || c.password != nil)
    }

    public var url: URL { URL(string: origin)! }

    /// The name to show: no scheme when it is the usual one.
    public var description: String { "\(host)\(port.map { ":\($0)" } ?? "")" }

    /// An address under this home. Every part is encoded, so text from data
    /// (a metric's code, a record's id) cannot reach another path.
    func url(_ path: [String], query: [(String, String)] = []) -> URL? {
        guard !path.contains(where: { $0 == "." || $0 == ".." || $0.isEmpty }) else { return nil }
        var s = origin + "/" + path.map(Self.encode).joined(separator: "/")
        if !query.isEmpty { s += "?" + query.map { "\(Self.encode($0))=\(Self.encode($1))" }.joined(separator: "&") }
        return URL(string: s)
    }

    private static let unreserved = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.~")

    /// Percent-encodes everything but unreserved characters. `URLComponents`
    /// leaves a plus sign alone, which a server reads as a space.
    static func encode(_ s: String) -> String {
        s.addingPercentEncoding(withAllowedCharacters: unreserved) ?? ""
    }
}
