package ink.wolves.whitespace.push

import android.app.BroadcastOptions
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Binder
import android.os.Build
import java.util.UUID

/**
 * The app's side of UnifiedPush for Android 3.1.0: a push without Google,
 * through a distributor, an app that the person picks. Both sides talk in
 * broadcasts, and a secret token says which registration one is about.
 * https://codeberg.org/UnifiedPush/specifications/src/branch/main/specifications/android.md
 */
internal object UnifiedPush {
  private const val TO_DISTRIBUTOR = "org.unifiedpush.android.distributor"

  /** In place of a distributor that ended the registration. No app has such a name. */
  const val ENDED = "ended"

  fun store(context: Context) = context.getSharedPreferences("unified-push", Context.MODE_PRIVATE)

  /** The distributor that the person picked, or nothing for Google's way. */
  fun picked(context: Context) = store(context).getString("distributor", null).orEmpty()

  /** Registers nowhere yet. */
  fun pick(context: Context, distributor: String) {
    end(context)
    store(context).edit().putString("distributor", distributor).apply()
  }

  /**
   * Shows the distributor for a moment. Without that, Android may not let it
   * open its connection: the registration alone reaches it in the background.
   */
  fun link(distributor: String) =
    Intent(Intent.ACTION_VIEW, Uri.parse("unifiedpush://link")).setPackage(distributor)

  /** The installed distributors that are ready, with the names people know them by. */
  fun distributors(context: Context) = context.packageManager.let { apps ->
    apps.queryBroadcastReceivers(Intent("$TO_DISTRIBUTOR.REGISTER"), 0)
      .map { it.activityInfo.applicationInfo }
      .distinctBy { it.packageName }
      .map { mapOf("id" to it.packageName, "name" to apps.getApplicationLabel(it).toString()) }
  }

  /** Asks for an address that takes pushes signed with `key`. It comes to [UnifiedPushReceiver]. */
  fun register(context: Context, key: String, title: String, body: String) {
    val token = store(context).getString("token", null) ?: UUID.randomUUID().toString()
    store(context).edit()
      .putString("token", token).putString("title", title).putString("body", body).apply()
    send(context, "REGISTER", token) { putExtra("vapid", key) }
  }

  /** Ends the registration, if there is one. The distributor stays the picked one. */
  fun end(context: Context) {
    val token = store(context).getString("token", null) ?: return
    send(context, "UNREGISTER", token)
    store(context).edit().remove("token").remove("endpoint").apply()
  }

  fun send(context: Context, action: String, token: String, extras: Intent.() -> Unit = {}) {
    val intent = Intent("$TO_DISTRIBUTOR.$action").setPackage(picked(context))
      .putExtra("token", token).apply(extras)
    // Either tells the distributor which app asks.
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      val options = BroadcastOptions.makeBasic().setShareIdentityEnabled(true)
      context.sendBroadcast(intent, null, options.toBundle())
    } else {
      val nobody = Intent("org.unifiedpush.dummy_app")
      val us = PendingIntent.getBroadcast(context, 0, nobody, PendingIntent.FLAG_IMMUTABLE)
      context.sendBroadcast(intent.putExtra("pi", us))
    }
  }
}

/** What the distributor calls, also while no screen of the app exists. Any app can, so the token decides. */
class UnifiedPushReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    val store = UnifiedPush.store(context)
    val token = store.getString("token", null)
    if (token == null || intent.text("token") != token) return
    when (intent.action?.substringAfterLast('.')) {
      "NEW_ENDPOINT" -> {
        val endpoint = intent.text("endpoint") ?: return
        store.edit().putString("endpoint", endpoint).apply()
        PushModule.current?.registered(endpoint)
      }
      // What it carries is nothing (docs/decisions/0020-android-push-without-google.md).
      "MESSAGE" -> {
        show(
          context,
          store.getString("title", null).orEmpty(),
          store.getString("body", null).orEmpty(),
          UUID.randomUUID().toString(),
        )
        // A distributor drops an app that answers nothing for 30 days.
        intent.text("id")?.let { id -> UnifiedPush.send(context, "MESSAGE_ACK", token) { putExtra("id", id) } }
      }
      "UNREGISTERED" -> {
        store.edit().remove("token").remove("endpoint")
          .putString("distributor", UnifiedPush.ENDED).apply()
        PushModule.current?.ended()
      }
      // No address now. One that it gave before still holds. Without one, the
      // next try after a failure needs another token, but a server that is only
      // down gives its address to this one once it is back.
      "REGISTRATION_FAILED", "TEMP_UNAVAILABLE" -> {
        val known = store.getString("endpoint", null)
        val failed = intent.action?.endsWith("REGISTRATION_FAILED") == true
        if (known == null && failed) store.edit().remove("token").apply()
        PushModule.current?.noAnswer(known)
      }
    }
  }

  /** Another app may send something that cannot be read. */
  private fun Intent.text(name: String) = runCatching { getStringExtra(name) }.getOrNull()
}

/** The distributor binds to it for some seconds, so that Android lets the app show the push. */
class RaiseToForegroundService : Service() {
  override fun onBind(intent: Intent?) = Binder()
}
