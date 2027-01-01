package ink.wolves.whitespace.vault

import android.content.Context
import android.net.ConnectivityManager
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/** Says whether the person turned on Data Saver, which Android means for metered networks alone. */
class DataSaverModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespaceDataSaver")

    Function("isOn") {
      val network =
        appContext.reactContext?.getSystemService(Context.CONNECTIVITY_SERVICE)
          as? ConnectivityManager
      network != null &&
        network.isActiveNetworkMetered &&
        // The app may be on the person's list of exceptions. They still asked the phone to spare data.
        network.restrictBackgroundStatus != ConnectivityManager.RESTRICT_BACKGROUND_STATUS_DISABLED
    }
  }
}
