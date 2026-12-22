import ExpoModulesCore
import UIKit

/// Hands a file to the person through the system's file dialog. iOS takes the
/// file from the disk, so it lies in the app's temporary folder, readable only
/// while the phone is unlocked, until the dialog closes. The dialog moves it.
public class SaveFileModule: Module {
  private var dialog: SaveDialog?
  private let folder = FileManager.default.temporaryDirectory
    .appendingPathComponent("save", isDirectory: true)

  public func definition() -> ModuleDefinition {
    Name("WhitespaceSaveFile")

    // What a run left that ended while the dialog was open.
    OnCreate { try? FileManager.default.removeItem(at: self.folder) }

    AsyncFunction("save") { (name: String, _: String, bytes: Data, promise: Promise) in
      // On a screen that shows or closes a sheet, `present` does nothing and
      // says nothing.
      guard self.dialog == nil, let screen = self.appContext?.utilities?.currentViewController(),
        screen.presentedViewController == nil, !screen.isBeingPresented, !screen.isBeingDismissed,
        screen.viewIfLoaded?.window != nil
      else {
        promise.reject("ERR_SAVE", "no screen to show the dialog on")
        return
      }
      do {
        try FileManager.default.createDirectory(at: self.folder, withIntermediateDirectories: true)
        let file = self.folder.appendingPathComponent(name)
        try bytes.write(to: file, options: .completeFileProtection)
        let dialog = SaveDialog { saved in
          guard self.dialog != nil else { return }
          try? FileManager.default.removeItem(at: self.folder)
          self.dialog = nil
          promise.resolve(saved)
        }
        self.dialog = dialog
        let picker = UIDocumentPickerViewController(forExporting: [file])
        picker.delegate = dialog
        screen.present(picker, animated: true)
      } catch {
        try? FileManager.default.removeItem(at: self.folder)
        promise.reject("ERR_SAVE", "the file could not be written")
      }
    }.runOnQueue(.main)
  }
}

private class SaveDialog: NSObject, UIDocumentPickerDelegate {
  private let done: (Bool) -> Void

  init(done: @escaping (Bool) -> Void) {
    self.done = done
  }

  func documentPicker(_: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    done(true)
  }

  func documentPickerWasCancelled(_: UIDocumentPickerViewController) {
    done(false)
  }
}
