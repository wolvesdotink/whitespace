package ink.wolves.whitespace.push

import android.Manifest.permission.POST_NOTIFICATIONS
import android.content.Context
import android.os.Build
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationManagerCompat
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailabilityLight
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging
import expo.modules.interfaces.permissions.PermissionsStatus
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean

/**
 * An Android phone's side of a push, for `src/push/nativePush.ts`: the
 * permission, the Firebase installation id, and that a notification was
 * pressed.
 */
class PushModule : Module() {
  private val waiting = mutableListOf<Promise>()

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
      FirebaseApp.initializeApp(context)
      store(context).edit().putBoolean(REGISTERED, true).apply()
      FirebaseMessaging.getInstance().register().addOnFailureListener { error ->
        for (asked in take()) asked.reject(CodedException(error.message, error))
      }
    }

    AsyncFunction("end") { promise: Promise ->
      pressed.set(false)
      for (asked in take()) asked.reject(CodedException("ended", null))
      manager.cancelAll()
      // Firebase notes each day on which it starts, so not without need.
      val registered = store(context).getBoolean(REGISTERED, false)
      if (!registered || !takesPushes()) return@AsyncFunction promise.resolve(null)
      FirebaseApp.initializeApp(context)
      FirebaseMessaging.getInstance().unregister()
        .addOnSuccessListener {
          store(context).edit().remove(REGISTERED).apply()
          promise.resolve(null)
        }
        .addOnFailureListener { promise.reject(CodedException(it.message, it)) }
    }

    Function("takePress") { pressed.getAndSet(false) }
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
  private fun takesPushes() = FirebaseOptions.fromResource(context) != null &&
    GoogleApiAvailabilityLight.getInstance().isGooglePlayServicesAvailable(context) ==
    ConnectionResult.SUCCESS

  private fun granted() = permissions.hasGrantedPermissions(POST_NOTIFICATIONS)

  /** Whether the person's settings let the channel show something. */
  private fun shows() = manager.areNotificationsEnabled() &&
    manager.getNotificationChannelCompat(CHANNEL)?.importance !=
    NotificationManagerCompat.IMPORTANCE_NONE

  internal companion object {
    private var service = WeakReference<PushModule>(null)

    /** The module of the running app, if there is one. */
    val current: PushModule? get() = service.get()

    private val pressed = AtomicBoolean(false)

    /** Keeps a press until the app asks, and tells an app that listens. */
    fun press() {
      pressed.set(true)
      current?.sendEvent("pressed")
    }
  }
}
