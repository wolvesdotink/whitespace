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
      override fun onCreate(activity: Activity, savedInstanceState: Bundle?) =
        press(activityContext, activity.intent)

      override fun onNewIntent(intent: Intent?): Boolean {
        press(activityContext, intent)
        return false
      }
    })

  /**
   * Counts each press once. Android starts an app it had ended with the first
   * intent of its task, and one from the list of recent apps with the last, so
   * all of them stay known.
   */
  private fun press(context: Context, intent: Intent?) {
    val id = intent?.getStringExtra(PRESS) ?: return
    val store = context.getSharedPreferences("push", Context.MODE_PRIVATE)
    val known = store.getStringSet("pressed", null).orEmpty()
    if (id in known) return
    store.edit().putStringSet("pressed", known + id).apply()
    PushModule.press()
  }
}
