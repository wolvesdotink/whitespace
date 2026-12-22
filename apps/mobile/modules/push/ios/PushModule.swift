import ExpoModulesCore
import UIKit
import UserNotifications

/// The iPhone's side of a push, for `src/push/nativePush.ts`: the permission,
/// the device token, and that a notification was pressed.
public class PushModule: Module {
  // JavaScript has a thread of its own, and iOS calls the delegate on the main one.
  private static let lock = NSLock()
  private static weak var module: PushModule?
  private static var pressed = false

  /// The app's delegate tells this one what it hears from iOS.
  fileprivate static var current: PushModule? {
    get { lock.withLock { module } }
    set { lock.withLock { module = newValue } }
  }

  /// Sets whether a press waits for JavaScript, and answers whether one did.
  @discardableResult
  fileprivate static func setPressed(_ now: Bool) -> Bool {
    lock.withLock {
      defer { pressed = now }
      return pressed
    }
  }

  private var waiting: [Promise] = []

  public func definition() -> ModuleDefinition {
    Name("WhitespacePush")
    Events("pressed", "changed")

    OnCreate { PushModule.current = self }

    AsyncFunction("permission") { (promise: Promise) in
      UNUserNotificationCenter.current().getNotificationSettings { settings in
        let shows = [
          settings.alertSetting, settings.lockScreenSetting, settings.notificationCenterSetting,
        ].contains(.enabled)
        switch settings.authorizationStatus {
        case .notDetermined: promise.resolve("default")
        case .denied: promise.resolve("denied")
        // Allowed, but with every way to show it turned off.
        default: promise.resolve(shows ? "granted" : "denied")
        }
      }
    }

    AsyncFunction("ask") { (promise: Promise) in
      UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { yes, _ in
        promise.resolve(yes)
      }
    }

    // iOS answers each time, with the token of now, once it reached Apple.
    AsyncFunction("register") { (promise: Promise) in
      self.waiting.append(promise)
      UIApplication.shared.registerForRemoteNotifications()
    }.runOnQueue(.main)

    AsyncFunction("end") {
      PushModule.setPressed(false)
      self.answer(.failure(CancellationError()))
      UIApplication.shared.unregisterForRemoteNotifications()
      UNUserNotificationCenter.current().removeAllDeliveredNotifications()
    }.runOnQueue(.main)

    Function("takePress") { PushModule.setPressed(false) }
  }

  fileprivate func answer(_ result: Result<String, Error>) {
    if waiting.isEmpty, case .success = result { return sendEvent("changed") }
    for promise in waiting {
      switch result {
      case .success(let token): promise.resolve(token)
      case .failure(let error): promise.reject("ERR_PUSH", error.localizedDescription)
      }
    }
    waiting = []
  }
}

/// iOS wants a delegate before the app finished launching, or a press that
/// starts the app is lost.
public class PushAppDelegate: ExpoAppDelegateSubscriber, UNUserNotificationCenterDelegate {
  public func application(
    _: UIApplication, didFinishLaunchingWithOptions _: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    UNUserNotificationCenter.current().delegate = self
    return true
  }

  public func application(
    _: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data
  ) {
    PushModule.current?.answer(.success(token.map { String(format: "%02x", $0) }.joined()))
  }

  public func application(
    _: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error
  ) {
    PushModule.current?.answer(.failure(error))
  }

  /// Shows it also while the app is in front.
  public func userNotificationCenter(
    _: UNUserNotificationCenter, willPresent _: UNNotification,
    withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    done([.banner, .list, .sound])
  }

  public func userNotificationCenter(
    _: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler done: @escaping () -> Void
  ) {
    if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
      PushModule.setPressed(true)
      PushModule.current?.sendEvent("pressed")
    }
    done()
  }
}
