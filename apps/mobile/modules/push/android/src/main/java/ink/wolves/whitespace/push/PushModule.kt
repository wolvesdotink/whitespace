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
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean

/**
 * An Android phone's side of a push, for `src/push/nativePush.ts`: the
 * permission, the ways a push can take, the Firebase installation id or the
 * address of a distributor, and that a notification was pressed.
 */
class PushModule : Module() {
  private val waiting = mutableListOf<Promise>()
  private var linking: Promise? = null

  override fun definition() = ModuleDefinition {
    Name("WhitespacePush")
    Events("pressed", "changed")

    OnCreate { service = WeakReference(this@PushModule) }

    AsyncFunction("permission") { promise: Promise ->
      when {
        picked().isEmpty() && ways().isEmpty() -> promise.resolve("unsupported")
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

    AsyncFunction("ways") { ways() }

    Function("picked") { picked() }

    AsyncFunction("pick") { way: String, promise: Promise ->
      // What still waits asked the way before.
      for (asked in take()) asked.reject(CodedException("another way", null))
      UnifiedPush.pick(context, way)
      if (way.isEmpty()) return@AsyncFunction promise.resolve(null)
      linking = promise
      // Some have nothing to show.
      runCatching { appContext.throwingActivity.startActivityForResult(UnifiedPush.link(way), LINK) }
        .onFailure { linked() }
      // On the main thread, like the answer below: both touch `linking`.
    }.runOnQueue(Queues.MAIN)

    OnActivityResult { _, answer -> if (answer.requestCode == LINK) linked() }

    AsyncFunction("registerAtDistributor") { key: String, title: String, body: String, promise: Promise ->
      openChannel()
      synchronized(waiting) { waiting.add(promise) }
      UnifiedPush.register(context, key, title, body)
    }

    // Firebase hands the id to `onRegistered` each time, also when nothing changed.
    AsyncFunction("register") { promise: Promise ->
      openChannel()
      synchronized(waiting) { waiting.add(promise) }
      FirebaseApp.initializeApp(context)
      registration(context).createNewFile()
      FirebaseMessaging.getInstance().register().addOnFailureListener { error ->
        // What waits by now may have asked a distributor.
        val waits = synchronized(waiting) { waiting.remove(promise) }
        if (waits) promise.reject(CodedException(error.message, error))
      }
    }

    AsyncFunction("end") { promise: Promise ->
      pressed.set(false)
      for (asked in take()) asked.reject(CodedException("ended", null))
      manager.cancelAll()
      UnifiedPush.end(context)
      // Firebase notes each day on which it starts, so not without need.
      if (!registration(context).exists() || !takesPushes()) return@AsyncFunction promise.resolve(null)
      FirebaseApp.initializeApp(context)
      FirebaseMessaging.getInstance().unregister()
        .addOnSuccessListener {
          registration(context).delete()
          promise.resolve(null)
        }
        .addOnFailureListener { promise.reject(CodedException(it.message, it)) }
    }

    Function("takePress") { pressed.getAndSet(false) }
  }

  /** Called on Firebase's thread, and on the main one for a distributor. */
  internal fun registered(id: String) {
    val asked = take()
    if (asked.isEmpty()) sendEvent("changed")
    for (promise in asked) promise.resolve(id)
  }

  /** The distributor has no address now, but may have given out `known` before. */
  internal fun noAnswer(known: String?) {
    for (promise in take()) {
      if (known != null) promise.resolve(known) else promise.reject(CodedException("no address", null))
    }
  }

  /** The distributor ended the registration. */
  internal fun ended() {
    noAnswer(null)
    sendEvent("changed")
  }

  private fun picked() = UnifiedPush.picked(context)

  /** Google's way has no id and no name: the app has words of its own for it. */
  private fun ways() = UnifiedPush.distributors(context) +
    if (takesPushes()) listOf(mapOf("id" to "", "name" to "")) else emptyList()

  /** Again each time, so that its name follows the person's language. */
  private fun openChannel() {
    val high = NotificationManagerCompat.IMPORTANCE_HIGH
    val channel = NotificationChannelCompat.Builder(CHANNEL, high)
      .setName(context.getString(R.string.push_channel))
    manager.createNotificationChannel(channel.build())
  }

  private fun linked() {
    linking?.resolve(null)
    linking = null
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
    /** What the link of a distributor answers to. */
    private const val LINK = 4711

    @Volatile private var service = WeakReference<PushModule>(null)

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
