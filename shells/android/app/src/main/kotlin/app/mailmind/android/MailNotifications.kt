package app.mailmind.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import app.mailmind.core.CoreEvent
import app.mailmind.core.MessageRow
import java.time.LocalTime
import org.json.JSONObject

internal data class NotificationTarget(val account: String, val folder: String, val uid: Long) {
    companion object {
        const val ACTION = "app.mailmind.android.OPEN_NOTIFICATION"

        fun from(intent: Intent): NotificationTarget? {
            if (intent.action != ACTION) return null
            val account = intent.getStringExtra("account") ?: return null
            val folder = intent.getStringExtra("folder") ?: return null
            val uid = intent.getLongExtra("uid", -1)
            if (uid <= 0) return null
            return NotificationTarget(account, folder, uid)
        }
    }
}

/** New mail told in the phone's notifications, as far as the person's preferences and quiet hours let it. */
internal class MailNotifications(private val context: Context, private val mail: MailClient) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    /** Tell of the mail that a `new-mail` event names. It asks the engine, which may have closed meanwhile. */
    fun tell(event: CoreEvent) {
        val preferences = runCatching { mail.preferences() }.getOrNull() ?: return
        if (!allowed(preferences)) return
        val said = runCatching { JSONObject(event.data) }.getOrDefault(JSONObject())
        val account = said.string("account")
        val folder = said.string("folder").ifBlank { "INBOX" }
        val uid = said.optLong("uid")
        val named = account.isNotBlank() && uid > 0
        deliver(said, if (named) runCatching { mail.row(account, folder, uid) }.getOrNull() else null)
    }

    private fun allowed(preferences: MailPreferences): Boolean {
        if (!preferences.notifyNewMail || manager?.areNotificationsEnabled() != true) return false
        if (!preferences.quietHours) return true
        val now = LocalTime.now()
        val from = runCatching { LocalTime.parse(preferences.quietFrom) }.getOrNull() ?: return false
        val until = runCatching { LocalTime.parse(preferences.quietUntil) }.getOrNull() ?: return false
        val quiet = if (from <= until) now >= from && now < until else now >= from || now < until
        return !quiet
    }

    private fun deliver(event: JSONObject, message: MessageRow?) {
        val count = event.optInt("count")
        if (count < 1) return
        val notices = manager ?: return
        val title = message?.sender?.ifBlank { "New mail" } ?: "New mail"
        val words = message?.title ?: if (count == 1) "1 new message" else "$count new messages"
        val id = listOf(event.string("account"), event.string("folder"), event.optLong("uid"), count).hashCode()
        val intent = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP)
        if (message != null) {
            intent.action = NotificationTarget.ACTION
            intent.putExtra("account", message.account).putExtra("folder", message.folder).putExtra("uid", message.uid)
        }
        val open = PendingIntent.getActivity(context, id, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        notices.createNotificationChannel(NotificationChannel(CHANNEL, "New mail", NotificationManager.IMPORTANCE_DEFAULT))
        val generic = Notification.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_dialog_email).setContentTitle("MailMind").setContentText("New mail")
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .build()
        val notification = Notification.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setContentTitle(title).setContentText(words)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(generic)
            .setAutoCancel(true).setContentIntent(open)
            .build()
        try {
            notices.notify(id, notification)
        } catch (_: SecurityException) {
            // Android can revoke the permission between an event and its display.
        }
    }

    private companion object {
        const val CHANNEL = "mailmind.new-mail"
    }
}
