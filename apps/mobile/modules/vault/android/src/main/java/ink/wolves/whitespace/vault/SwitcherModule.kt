package ink.wolves.whitespace.vault

import android.os.Build
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/** Leaves the app's picture out of the app switcher. Android before 13 cannot, unless it also forbids screenshots. */
class SwitcherModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespaceSwitcher")

    AsyncFunction("hide") { on: Boolean ->
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        appContext.currentActivity?.setRecentsScreenshotEnabled(!on)
      }
    }.runOnQueue(Queues.MAIN)
  }
}
