import Foundation
import Security

/// Where the credential for a home is kept between launches.
public protocol TokenStore: Sendable {
    func token(for home: HomeAddress) throws -> String?
    func save(_ token: String, for home: HomeAddress) throws
    func forget(_ home: HomeAddress) throws
    func forgetAll() throws
}

/// The Keychain, on this device only: never synced, never in a backup that
/// another device could read.
///
/// On a Mac the "data protection" keychain gives that guarantee, but only to
/// an app signed with a team's certificate. An ad hoc signed app gets
/// `errSecMissingEntitlement` there and falls back to the login keychain: a
/// file that iCloud does not sync, encrypted with the login password, whose
/// item only this build of the app may read without asking.
public struct KeychainTokenStore: TokenStore {
    let service: String

    /// A copy of the app under another bundle id has its own items.
    public init(service: String = (Bundle.main.bundleIdentifier ?? "app.mirrorself") + ".home-token") {
        self.service = service
    }

    public struct Failure: LocalizedError, Equatable {
        public let status: OSStatus
        public var errorDescription: String? {
            let text = SecCopyErrorMessageString(status, nil) as String? ?? "error"
            return "The Keychain refused: \(text) (\(status))"
        }
    }

    public func token(for home: HomeAddress) throws -> String? {
        try anyKeychain { base in
            var q = base.merging(item(home)) { a, _ in a }
            q[kSecReturnData] = true
            q[kSecMatchLimit] = kSecMatchLimitOne
            var out: CFTypeRef?
            let status = SecItemCopyMatching(q as CFDictionary, &out)
            if status == errSecItemNotFound { return nil }
            guard status == errSecSuccess else { throw Failure(status: status) }
            return (out as? Data).flatMap { String(data: $0, encoding: .utf8) }
        }
    }

    public func save(_ token: String, for home: HomeAddress) throws {
        try anyKeychain { base in
            let q = base.merging(item(home)) { a, _ in a }
            // Replaced, not updated: an item left by another build of the app
            // would keep that build as the only one allowed to read it.
            let gone = SecItemDelete(q as CFDictionary)
            guard gone == errSecSuccess || gone == errSecItemNotFound else { throw Failure(status: gone) }
            var new = q
            new[kSecValueData] = Data(token.utf8)
            new[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            new[kSecAttrLabel] = "MirrorSelf (\(home))"
            let status = SecItemAdd(new as CFDictionary, nil)
            guard status == errSecSuccess else { throw Failure(status: status) }
        }
    }

    public func forget(_ home: HomeAddress) throws { try delete(item(home)) }

    public func forgetAll() throws { try delete([kSecClass: kSecClassGenericPassword, kSecAttrService: service]) }

    private func delete(_ query: [CFString: Any]) throws {
        try anyKeychain { base in
            var q = base.merging(query) { a, _ in a }
            #if os(macOS)
            q[kSecMatchLimit] = kSecMatchLimitAll
            #endif
            let status = SecItemDelete(q as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else { throw Failure(status: status) }
        }
    }

    private func item(_ home: HomeAddress) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: home.origin, kSecAttrSynchronizable: false]
    }

    private func anyKeychain<T>(_ f: ([CFString: Any]) throws -> T) throws -> T {
        #if os(macOS)
        do {
            return try f([kSecUseDataProtectionKeychain: true])
        } catch let e as Failure where e.status == errSecMissingEntitlement {
            return try f([:])
        }
        #else
        return try f([:])
        #endif
    }
}
