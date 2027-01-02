package ink.wolves.whitespace.push

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.io.File

/** What Firebase calls, also while no screen of the app exists. */
class PushService : FirebaseMessagingService() {
  /** A push can start the app's process, and nothing else starts Firebase there. */
  override fun onCreate() {
    FirebaseApp.initializeApp(this)
    super.onCreate()
  }

  /** Firebase may also call it after the person picked a distributor. */
  override fun onRegistered(installationId: String) {
    if (UnifiedPush.picked(this).isEmpty()) PushModule.current?.registered(installationId)
  }

  /** Firebase shows the notification itself, but not while the app is in front. */
  override fun onMessageReceived(message: RemoteMessage) {
    val hub = message.notification ?: return
    val isNews = hub.titleLocalizationKey == "push_news_title"
    show(
      this,
      getString(if (isNews) R.string.push_news_title else R.string.push_title),
      getString(if (isNews) R.string.push_news_body else R.string.push_body),
      message.messageId ?: message.sentTime.toString(),
    )
  }
}

/** The channel the manifest names, and the extra with the message's id that Firebase puts on a press. */
internal const val CHANNEL = "account"
internal const val PRESS = "google.message_id"

/** Exists while this phone may be registered. No backup carries it to another phone. */
internal fun registration(context: Context) = File(context.noBackupFilesDir, "push-registered")

/** The same notification as the one Firebase makes of the hub's push. Each press counts once for `id`. */
internal fun show(context: Context, title: String, body: String, id: String) {
  val open = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return
  open.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP).putExtra(PRESS, id)
  val press = PendingIntent.getActivity(
    context, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
  )
  val notification = NotificationCompat.Builder(context, CHANNEL)
    .setSmallIcon(R.drawable.push)
    .setContentTitle(title)
    .setContentText(body)
    .setContentIntent(press)
    .setAutoCancel(true)
    .build()
  // The tag of the hub's push: a later one takes its place.
  NotificationManagerCompat.from(context).notify("wake", 0, notification)
}
