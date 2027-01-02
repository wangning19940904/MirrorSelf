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
        for keychain in Self.keychains {
            var q = keychain.merging(item(home)) { a, _ in a }
            q[kSecReturnData] = true
            q[kSecMatchLimit] = kSecMatchLimitOne
            var out: CFTypeRef?
            let status = SecItemCopyMatching(q as CFDictionary, &out)
            if Self.nothingThere(status) { continue }
            guard status == errSecSuccess else { throw Failure(status: status) }
            return (out as? Data).flatMap { String(data: $0, encoding: .utf8) }
        }
        return nil
    }

    public func save(_ token: String, for home: HomeAddress) throws {
        // Replaced, not updated: an item left by another build of the app
        // would keep that build as the only one allowed to read it.
        try forget(home)
        var status = errSecMissingEntitlement
        for keychain in Self.keychains where status == errSecMissingEntitlement {
            var new = keychain.merging(item(home)) { a, _ in a }
            new[kSecValueData] = Data(token.utf8)
            new[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            new[kSecAttrLabel] = "MirrorSelf (\(home))"
            status = SecItemAdd(new as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw Failure(status: status) }
    }

    public func forget(_ home: HomeAddress) throws { try delete(item(home)) }

    public func forgetAll() throws { try delete([kSecClass: kSecClassGenericPassword, kSecAttrService: service]) }

    private func delete(_ query: [CFString: Any]) throws {
        for keychain in Self.keychains {
            var q = keychain.merging(query) { a, _ in a }
            #if os(macOS)
            q[kSecMatchLimit] = kSecMatchLimitAll
            #endif
            var status = SecItemDelete(q as CFDictionary)
            #if os(macOS)
            if status == errSecInvalidOwnerEdit { status = removeByReference(q) }
            #endif
            guard status == errSecSuccess || Self.nothingThere(status) else { throw Failure(status: status) }
        }
    }

    #if os(macOS)
    /// `SecItemDelete` refuses an item that an earlier ad hoc signed build of
    /// this app left in the login keychain, so that after a rebuild one could
    /// neither sign in again nor sign out. Deleting it by reference works.
    private func removeByReference(_ query: [CFString: Any]) -> OSStatus {
        var q = query
        q[kSecReturnRef] = true
        q[kSecMatchLimit] = kSecMatchLimitAll
        var out: CFTypeRef?
        let found = SecItemCopyMatching(q as CFDictionary, &out)
        guard found == errSecSuccess else { return found }
        let login: any LoginKeychain = SystemLoginKeychain()
        for item in out as? [SecKeychainItem] ?? [] {
            let status = login.delete(item)
            guard status == errSecSuccess || status == errSecItemNotFound else { return status }
        }
        return errSecSuccess
    }
    #endif

    private func item(_ home: HomeAddress) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: home.origin, kSecAttrSynchronizable: false]
    }

    /// The keychains to look in, the preferred one first. Without the
    /// entitlement the data protection keychain refuses to add an item, but
    /// says of every other request only that there is no such item, so that
    /// reading and deleting always go through both.
    private static var keychains: [[CFString: Any]] {
        #if os(macOS)
        [[kSecUseDataProtectionKeychain: true], [:]]
        #else
        [[:]]
        #endif
    }

    private static func nothingThere(_ status: OSStatus) -> Bool {
        status == errSecItemNotFound || status == errSecMissingEntitlement
    }
}

#if os(macOS)
/// The login keychain is deprecated as a whole and has no newer call for this;
/// through a protocol, its use here is no warning in every build.
private protocol LoginKeychain {
    func delete(_ item: SecKeychainItem) -> OSStatus
}

private struct SystemLoginKeychain: LoginKeychain {
    @available(macOS, deprecated: 10.10)
    func delete(_ item: SecKeychainItem) -> OSStatus { SecKeychainItemDelete(item) }
}
#endif
