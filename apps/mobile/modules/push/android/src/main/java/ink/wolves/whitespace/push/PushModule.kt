package ink.wolves.whitespace.push

import android.Manifest.permission.POST_NOTIFICATIONS
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationManagerCompat
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailabilityLight
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import expo.modules.interfaces.permissions.PermissionsStatus
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.lang.ref.WeakReference

/**
 * An Android phone's side of a push, for `src/push/nativePush.ts`: the
 * permission, the Firebase installation id, and that a notification was
 * pressed.
 */
class PushModule : Module() {
  private val waiting = mutableListOf<Promise>()

  @Volatile private var pressed = false

  override fun definition() = ModuleDefinition {
    Name("WhitespacePush")
    Events("pressed", "changed")

    OnCreate { service = WeakReference(this@PushModule) }

    AsyncFunction("permission") { promise: Promise ->
      when {
        !takesPushes() -> promise.resolve("unsupported")
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || granted() ->
          promise.resolve(if (shows()) "granted" else "denied")
        else -> permissions.getPermissions({ answers ->
          val answer = answers[POST_NOTIFICATIONS]
          promise.resolve(if (answer?.canAskAgain == true) "default" else "denied")
        }, POST_NOTIFICATIONS)
      }
    }

    AsyncFunction("ask") { promise: Promise ->
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
        promise.resolve(shows())
      } else {
        permissions.askForPermissions({ answers ->
          promise.resolve(answers[POST_NOTIFICATIONS]?.status == PermissionsStatus.GRANTED)
        }, POST_NOTIFICATIONS)
      }
    }

    // Firebase hands the id to `onRegistered` each time, also when nothing changed.
    AsyncFunction("register") { promise: Promise ->
      // Again each time, so that its name follows the person's language.
      val high = NotificationManagerCompat.IMPORTANCE_HIGH
      val channel = NotificationChannelCompat.Builder(CHANNEL, high)
        .setName(context.getString(R.string.push_channel))
      manager.createNotificationChannel(channel.build())
      synchronized(waiting) { waiting.add(promise) }
      FirebaseMessaging.getInstance().register().addOnFailureListener { error ->
        for (asked in take()) asked.reject(CodedException(error.message, error))
      }
    }

    AsyncFunction("end") { promise: Promise ->
      pressed = false
      manager.cancelAll()
      // Without a registration this asks nobody.
      if (!takesPushes()) return@AsyncFunction promise.resolve(null)
      FirebaseMessaging.getInstance().unregister()
        .addOnSuccessListener { promise.resolve(null) }
        .addOnFailureListener { promise.reject(CodedException(it.message, it)) }
    }

    OnNewIntent { intent ->
      if (isPress(intent)) sendEvent("pressed")
    }

    // The press that started the app stands in the activity's intent.
    Function("takePress") {
      isPress(appContext.currentActivity?.intent)
      pressed.also { pressed = false }
    }
  }

  /** Called on Firebase's thread. */
  internal fun registered(id: String) {
    val asked = take()
    if (asked.isEmpty()) sendEvent("changed")
    for (promise in asked) promise.resolve(id)
  }

  private fun take() = synchronized(waiting) { waiting.toList().also { waiting.clear() } }

  private val context: Context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  private val manager get() = NotificationManagerCompat.from(context)

  private val permissions
    get() = appContext.permissions ?: throw Exceptions.PermissionsModuleNotFound()

  /** Whether the build knows a Firebase project and the phone has Google's services. */
  private fun takesPushes() = FirebaseApp.getApps(context).isNotEmpty() &&
    GoogleApiAvailabilityLight.getInstance().isGooglePlayServicesAvailable(context) ==
    ConnectionResult.SUCCESS

  private fun granted() = permissions.hasGrantedPermissions(POST_NOTIFICATIONS)

  /** Whether the person's settings let the channel show something. */
  private fun shows() = manager.areNotificationsEnabled() &&
    manager.getNotificationChannelCompat(CHANNEL)?.importance !=
    NotificationManagerCompat.IMPORTANCE_NONE

  /** Remembers a press on a notification that `intent` stands for, once. */
  private fun isPress(intent: Intent?): Boolean {
    if (intent?.hasExtra(PRESS) != true) return false
    intent.removeExtra(PRESS)
    // Opened from the list of recent apps, Android hands over the old intent again.
    val again = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
    if (!again) pressed = true
    return !again
  }

  internal companion object {
    private var service = WeakReference<PushModule>(null)

    /** The module of the running app, if there is one. */
    val current: PushModule? get() = service.get()
  }
}
