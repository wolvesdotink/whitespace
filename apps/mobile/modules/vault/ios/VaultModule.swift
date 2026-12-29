import AVFoundation
import CryptoKit
import ExpoModulesCore
import LocalAuthentication
import Security

/// `ws_native_unlock` of crates/ws-native.
@_silgen_name("ws_native_unlock")
private func wsNativeUnlock(
  _ device: UnsafeRawPointer, _ folder: UnsafePointer<CChar>
) -> Bool

/// `ws_native_hand_root` of crates/ws-native.
@_silgen_name("ws_native_hand_root")
private func wsNativeHandRoot(_ root: UnsafeRawPointer) -> Bool

private struct VaultError: Error, CustomStringConvertible {
  let description: String
}

/// Holds the two storage keys of crates/ws-native in the Keychain, readable
/// only on this device while it is unlocked, and hands them to the native
/// library: the one of the root key for one use at a time, and the other one
/// as the app starts. JavaScript gets neither.
///
/// The Keychain keeps its items when the app is deleted, and the folder goes
/// with the app. So a missing folder means a new installation: the keys that
/// are left open nothing any more, and new ones take their place.
public class VaultModule: Module {
  /// The question of `ask` that is open. Only the main queue reads and writes it.
  private var question: LAContext?

  public func definition() -> ModuleDefinition {
    Name("WhitespaceVault")

    Function("unlock") { try self.unlock() }

    Function("handRootKey") {
      let root = try self.read("root") ?? self.make("root")
      if !root.withUnsafeBytes({ wsNativeHandRoot($0.baseAddress!) }) {
        throw VaultError(description: "the native library refused the key of the root key")
      }
    }

    Function("hasLock") { hasLock(LAContext()) }

    // `ScreenLock` of apps/mobile/src/session/screenLock.ts says what each answer means.
    AsyncFunction("ask") { (title: String, promise: Promise) in
      self.question?.invalidate()
      let question = LAContext()
      guard hasLock(question) else { return promise.resolve("cannot") }
      self.question = question
      question.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: title) { done, _ in
        DispatchQueue.main.async {
          if self.question === question { self.question = nil }
          promise.resolve(done ? "yes" : "no")
        }
      }
    }.runOnQueue(.main)

    Function("closeQuestion") {
      DispatchQueue.main.async { self.question?.invalidate() }
    }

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
    try files.createDirectory(
      at: folder, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.complete])
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try folder.setResourceValues(values)
    let taken = device.withUnsafeBytes { wsNativeUnlock($0.baseAddress!, folder.path) }
    if !taken { throw VaultError(description: "the native library refused the storage key") }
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

/// Whether the phone has a passcode, without which nothing can ask. A face or
/// a finger that is locked out still has the passcode behind it.
private func hasLock(_ context: LAContext) -> Bool {
  var error: NSError?
  if context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) { return true }
  return (error as? LAError)?.code != .passcodeNotSet
}
