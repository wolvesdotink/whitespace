import ExpoModulesCore
import UIKit

/// Covers the app before iOS takes its picture for the app switcher.
public class SwitcherModule: Module {
  private var hides = false
  private var cover: UIView?

  public func definition() -> ModuleDefinition {
    Name("WhitespaceSwitcher")

    AsyncFunction("hide") { (on: Bool) in self.hides = on }.runOnQueue(.main)

    OnAppEntersBackground {
      guard self.hides, self.cover == nil,
        let window = self.appContext?.utilities?.currentViewController()?.view.window
      else { return }
      let cover = UIView(frame: window.bounds)
      cover.backgroundColor = .black
      window.addSubview(cover)
      self.cover = cover
    }

    OnAppEntersForeground {
      self.cover?.removeFromSuperview()
      self.cover = nil
    }
  }
}
