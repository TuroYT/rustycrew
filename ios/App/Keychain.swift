import CryptoKit
import Foundation
import Security

/// Small secrets that stay on this device and go into no backup. They can be read while it is
/// locked, once it has been unlocked since it started: the connections return without the user.
enum Keychain {
    private static let service = "app.rustycrew.keys"

    private static func item(_ name: String?) -> [CFString: Any] {
        var item: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecUseDataProtectionKeychain: true,
        ]
        if let name { item[kSecAttrAccount] = name }
        return item
    }

    static func read(_ name: String) throws -> Data? {
        var query = item(name)
        query[kSecReturnData] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &found)
        if status == errSecItemNotFound { return nil }
        try check(status)
        return found as? Data
    }

    static func write(_ name: String, _ secret: Data) throws {
        try delete(name)
        var new = item(name)
        new[kSecValueData] = secret
        new[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        try check(SecItemAdd(new as CFDictionary, nil))
    }

    /// Every one of them without a name.
    static func delete(_ name: String? = nil) throws {
        let status = SecItemDelete(item(name) as CFDictionary)
        if status != errSecItemNotFound { try check(status) }
    }

    private static func check(_ status: OSStatus) throws {
        guard status != errSecSuccess else { return }
        let words = SecCopyErrorMessageString(status, nil) as String?
        throw ShellError.Failed(reason: words ?? "Keychain \(status)")
    }
}

/// The core knows only one kind of failure of the shell.
func guarded<Value>(_ call: () throws -> Value) throws -> Value {
    do {
        return try call()
    } catch let error as ShellError {
        throw error
    } catch {
        throw ShellError.Failed(reason: error.localizedDescription)
    }
}

/// One P-256 key for each machine, made by the Secure Enclave. What the keychain holds is the key
/// sealed for this one chip, which alone can use it.
final class PhoneKeys: Keystore, @unchecked Sendable {
    // No unlock is asked for each use, see `Keychain`.
    func create(alias: String) throws -> Data {
        try guarded {
            #if targetEnvironment(simulator)
            let key = P256.Signing.PrivateKey()
            try Keychain.write(name(alias), key.rawRepresentation)
            #else
            var problem: Unmanaged<CFError>?
            let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, .privateKeyUsage, &problem
            )
            guard let access else { throw problem!.takeRetainedValue() as Error }
            let key = try SecureEnclave.P256.Signing.PrivateKey(accessControl: access)
            try Keychain.write(name(alias), key.dataRepresentation)
            #endif
            return key.publicKey.x963Representation
        }
    }

    func sign(alias: String, message: Data) throws -> Data {
        try guarded {
            guard let sealed = try Keychain.read(name(alias)) else {
                throw ShellError.Failed(reason: t(
                    "the key of this machine is gone, pair again",
                    "la clé de cette machine a disparu, associez-la à nouveau"
                ))
            }
            #if targetEnvironment(simulator)
            let key = try P256.Signing.PrivateKey(rawRepresentation: sealed)
            #else
            let key = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: sealed)
            #endif
            return try key.signature(for: message).derRepresentation
        }
    }

    func delete(alias: String) throws {
        try guarded { try Keychain.delete(name(alias)) }
    }

    private func name(_ alias: String) -> String { "machine." + alias }
}

/// The list of machines: AES-256-GCM under a key of the keychain.
final class PhoneVault: Vault, @unchecked Sendable {
    private static let key = "vault"
    private let file: URL

    /// `folder` goes into no backup: without the keys of this device the list is worth nothing.
    init(folder: URL) throws {
        file = folder.appendingPathComponent("machines")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var kept = URLResourceValues()
        kept.isExcludedFromBackup = true
        var folder = folder
        try folder.setResourceValues(kept)
        // The keychain outlives an app that is deleted, its files do not. An app that is installed
        // again starts anew.
        if !FileManager.default.fileExists(atPath: file.path) { try Keychain.delete() }
    }

    func load() throws -> Data? {
        try guarded {
            guard FileManager.default.fileExists(atPath: file.path) else { return nil }
            let sealed = try AES.GCM.SealedBox(combined: Data(contentsOf: file))
            guard let key = try Keychain.read(Self.key) else {
                throw ShellError.Failed(reason: t("the key of the file is gone", "la clé du fichier a disparu"))
            }
            return try AES.GCM.open(sealed, using: SymmetricKey(data: key))
        }
    }

    func save(bytes: Data) throws {
        try guarded {
            let key: SymmetricKey
            if let known = try Keychain.read(Self.key) {
                key = SymmetricKey(data: known)
            } else {
                key = SymmetricKey(size: .bits256)
                try Keychain.write(Self.key, key.withUnsafeBytes { Data($0) })
            }
            // `combined` is missing only for a nonce of another length than the usual one.
            let sealed = try AES.GCM.seal(bytes, using: key).combined!
            try sealed.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
    }
}
