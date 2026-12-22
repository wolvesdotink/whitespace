package ink.wolves.whitespace.push

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import expo.modules.core.interfaces.Package
import expo.modules.core.interfaces.ReactActivityLifecycleListener

/** Hears of a press on a notification, also before the JavaScript runs. */
class PushPackage : Package {
  override fun createReactActivityLifecycleListeners(activityContext: Context) =
    listOf(object : ReactActivityLifecycleListener {
      /**
       * Android starts an app it had ended with the intent its task began
       * with, however long ago, so a press in that one counts once.
       */
      override fun onCreate(activity: Activity, savedInstanceState: Bundle?) {
        val press = activity.intent?.getStringExtra(PRESS) ?: return
        val store = activity.getSharedPreferences("push", Context.MODE_PRIVATE)
        if (store.getString(PRESS, null) == press) return
        store.edit().putString(PRESS, press).apply()
        PushModule.press()
      }

      override fun onNewIntent(intent: Intent?): Boolean {
        if (intent?.hasExtra(PRESS) == true) PushModule.press()
        return false
      }
    })
}
