import ExpoModulesCore
import UIKit

/// Covers the app before iOS takes its picture for the app switcher.
public class SwitcherModule: Module {
  private var hides = false
  private var cover: UIView?
  private var leaving: NSObjectProtocol?

  public func definition() -> ModuleDefinition {
    Name("WhitespaceSwitcher")

    AsyncFunction("hide") { (on: Bool) in self.hides = on }.runOnQueue(.main)

    // The switcher shows the app live before the app enters the background.
    OnCreate {
      self.leaving = NotificationCenter.default.addObserver(
        forName: UIApplication.willResignActiveNotification, object: nil, queue: nil
      ) { [weak self] _ in MainActor.assumeIsolated { self?.hide() } }
    }

    OnDestroy {
      if let leaving = self.leaving { NotificationCenter.default.removeObserver(leaving) }
    }

    // For a `hide` that came after the app resigned.
    OnAppEntersBackground { MainActor.assumeIsolated { self.hide() } }

    OnAppBecomesActive {
      self.cover?.removeFromSuperview()
      self.cover = nil
    }
  }

  @MainActor private func hide() {
    guard hides, cover == nil,
      let window = appContext?.utilities?.currentViewController()?.view.window
    else { return }
    let cover = UIView(frame: window.bounds)
    cover.backgroundColor = .black
    window.addSubview(cover)
    self.cover = cover
  }
}
