import AuthenticationServices
import CryptoKit
import ExpoModulesCore

/// Passkeys as a source of one secret each, by the PRF extension. It answers
/// `nativePasskeys` of packages/crypto/src/passkey.ts, which says what each
/// reason means. iOS has the extension from version 18.
public class PasskeyModule: Module {
  /// Closes the sheet that is open. iOS shows one at a time.
  private var close: (() -> Void)?

  public func definition() -> ModuleDefinition {
    Name("WhitespacePasskey")

    AsyncFunction("create") {
      (host: String, account: Data, name: String, existing: [Data], input: Data, promise: Promise) in
      guard #available(iOS 18.0, *) else { return promise.resolve(["reason": "unsupported"]) }
      let request = ASAuthorizationPlatformPublicKeyCredentialProvider(
        relyingPartyIdentifier: host
      ).createCredentialRegistrationRequest(
        challenge: challenge(), name: name, userID: account)
      request.userVerificationPreference = .required
      request.excludedCredentials = existing.map(described)
      request.prf = .inputValues(.init(saltInput1: input))
      self.show(request, promise)
    }.runOnQueue(.main)

    AsyncFunction("open") { (host: String, ids: [Data], input: Data, promise: Promise) in
      guard #available(iOS 18.0, *) else { return promise.resolve(["reason": "unsupported"]) }
      let request = ASAuthorizationPlatformPublicKeyCredentialProvider(
        relyingPartyIdentifier: host
      ).createCredentialAssertionRequest(challenge: challenge())
      request.userVerificationPreference = .required
      request.allowedCredentials = ids.map(described)
      request.prf = .inputValues(.init(saltInput1: input))
      self.show(request, promise)
    }.runOnQueue(.main)

    Function("close") {
      DispatchQueue.main.async { self.close?() }
    }
  }

  @available(iOS 18.0, *)
  private func show(_ request: ASAuthorizationRequest, _ promise: Promise) {
    guard close == nil, let window = appContext?.utilities?.currentViewController()?.view.window
    else {
      promise.reject("ERR_PASSKEY", "no window to show the sheet on")
      return
    }
    let sheet = PasskeySheet(request, over: window) { answer in
      self.close = nil
      promise.resolve(answer)
    }
    close = sheet.close
    sheet.show()
  }
}

/// Nobody checks the signature, so the challenge is thrown away.
private func challenge() -> Data {
  SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
}

private func described(_ id: Data) -> ASAuthorizationPlatformPublicKeyCredentialDescriptor {
  ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: id)
}

@available(iOS 18.0, *)
private class PasskeySheet: NSObject, ASAuthorizationControllerDelegate,
  ASAuthorizationControllerPresentationContextProviding
{
  private let controller: ASAuthorizationController
  private let window: UIWindow
  /// Hears the first answer. A closed sheet gives another one, which nobody waits for.
  /// Only the main queue reads and writes it. iOS does not promise to answer there.
  private var done: (([String: Any?]) -> Void)?

  init(
    _ request: ASAuthorizationRequest, over window: UIWindow,
    done: @escaping ([String: Any?]) -> Void
  ) {
    controller = ASAuthorizationController(authorizationRequests: [request])
    self.window = window
    self.done = done
  }

  func show() {
    controller.delegate = self
    controller.presentationContextProvider = self
    controller.performRequests()
  }

  func close() {
    controller.cancel()
    finish(["reason": "dismissed"])
  }

  private func finish(_ answer: [String: Any?]) {
    let first = done
    done = nil
    first?(answer)
  }

  func presentationAnchor(for _: ASAuthorizationController) -> ASPresentationAnchor { window }

  func authorizationController(
    controller _: ASAuthorizationController, didCompleteWithAuthorization made: ASAuthorization
  ) {
    DispatchQueue.main.async {
      switch made.credential {
      case let new as ASAuthorizationPlatformPublicKeyCredentialRegistration:
        self.answer(new.credentialID, nil, new.prf?.first)
      case let used as ASAuthorizationPlatformPublicKeyCredentialAssertion:
        self.answer(used.credentialID, used.userID, used.prf?.first)
      default:
        self.finish(["reason": "failed"])
      }
    }
  }

  func authorizationController(
    controller _: ASAuthorizationController, didCompleteWithError error: Error
  ) {
    DispatchQueue.main.async {
      switch (error as? ASAuthorizationError)?.code {
      // Also without a passkey that fits: iOS says so on its sheet, not to the app.
      case .canceled: self.finish(["reason": "dismissed"])
      case .matchedExcludedCredential: self.finish(["reason": "already_there"])
      default: self.finish(["reason": "failed"])
      }
    }
  }

  private func answer(_ id: Data, _ account: Data?, _ secret: SymmetricKey?) {
    finish(["id": id, "account": account, "secret": secret?.withUnsafeBytes { Data($0) }])
  }
}
