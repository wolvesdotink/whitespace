import AVFoundation
import CryptoKit
import ExpoModulesCore
import Security

/// `ws_native_unlock` of crates/ws-native.
@_silgen_name("ws_native_unlock")
private func wsNativeUnlock(
  _ device: UnsafeRawPointer, _ root: UnsafeRawPointer, _ folder: UnsafePointer<CChar>
) -> Bool

private struct VaultError: Error, CustomStringConvertible {
  let description: String
}

/// Holds the two storage keys of crates/ws-native in the Keychain, readable
/// only on this device while it is unlocked, and hands them to the native
/// library. JavaScript gets neither.
///
/// The Keychain keeps its items when the app is deleted, and the folder goes
/// with the app. So a missing folder means a new installation: the keys that
/// are left open nothing any more, and new ones take their place.
public class VaultModule: Module {
  public func definition() -> ModuleDefinition {
    Name("WhitespaceVault")

    Function("unlock") { try self.unlock() }

    Function("forgetRootKey") {
      try self.delete("root")
      try self.unlock()
    }

    // The answers of the hub that `fetch` kept on disk. No JavaScript reaches them.
    Function("emptyNetworkCache") { URLCache.shared.removeAllCachedResponses() }

    // Whether the system asks for the microphone as a video is recorded.
    Function("asksForMicrophone") {
      AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined
    }
  }

  private func unlock() throws {
    let files = FileManager.default
    var folder = try files.url(
      for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true
    ).appendingPathComponent("vault", isDirectory: true)
    // Before the look at the folder: on a locked phone this throws, and
    // nothing is taken for a new installation.
    var kept = try read("device")
    if kept == nil || !files.fileExists(atPath: folder.path) {
      try delete("device")
      try delete("root")
      if files.fileExists(atPath: folder.path) { try files.removeItem(at: folder) }
      kept = nil
    }
    let device = try kept ?? make("device")
    let root = try read("root") ?? make("root")
    try files.createDirectory(
      at: folder, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.complete])
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try folder.setResourceValues(values)
    let taken = device.withUnsafeBytes { device in
      root.withUnsafeBytes { root in
        wsNativeUnlock(device.baseAddress!, root.baseAddress!, folder.path)
      }
    }
    if !taken { throw VaultError(description: "the native library refused the storage keys") }
  }

  private func item(_ name: String) -> [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: "ink.wolves.whitespace.vault",
      kSecAttrAccount: name,
    ]
  }

  private func read(_ name: String) throws -> Data? {
    var found: CFTypeRef?
    let query = item(name).merging([kSecReturnData: true]) { $1 }
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let key = found as? Data, key.count == 32 else {
      throw VaultError(description: "the Keychain did not give the \(name) key: \(status)")
    }
    return key
  }

  private func make(_ name: String) throws -> Data {
    let key = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
    let new = item(name).merging([
      kSecValueData: key,
      kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    ]) { $1 }
    let status = SecItemAdd(new as CFDictionary, nil)
    if status != errSecSuccess {
      throw VaultError(description: "the Keychain did not take the \(name) key: \(status)")
    }
    return key
  }

  private func delete(_ name: String) throws {
    let status = SecItemDelete(item(name) as CFDictionary)
    if status != errSecSuccess && status != errSecItemNotFound {
      throw VaultError(description: "the Keychain did not delete the \(name) key: \(status)")
    }
  }
}
