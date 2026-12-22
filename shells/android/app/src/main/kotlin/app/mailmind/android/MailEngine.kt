package app.mailmind.android

import android.content.Context
import app.mailmind.core.CoreEvent
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * The mail engine of this process, which every activity's model shares. There can be two of those at once, as another
 * app opens one for an address or one is left while it still sends, and two engines over one mailbox would each send
 * what waits in its outbox.
 */
internal object MailEngine {
    private var client: MailClient? = null
    private val listeners = CopyOnWriteArrayList<(CoreEvent) -> Unit>()
    private val shown = AtomicInteger() // the activities on the screen
    private val telling = Executors.newSingleThreadExecutor() // new mail, as the core is not asked on its own thread

    /** The engine, opened for the first who joins. Each hears its events until it leaves, on the engine's thread. */
    @Synchronized
    fun join(context: Context, heard: (CoreEvent) -> Unit): MailClient {
        val open = client ?: MailClient.open(context).also { opened ->
            val notifications = MailNotifications(context, opened)
            opened.listen { event ->
                if (event.name == "new-mail" && shown.get() == 0) telling.execute { notifications.tell(event) }
                listeners.forEach { it(event) }
            }
            client = opened
        }
        listeners += heard
        return open
    }

    /** The last who leaves closes it, and whoever joins meanwhile waits for that. */
    @Synchronized
    fun leave(heard: (CoreEvent) -> Unit) {
        listeners -= heard
        if (listeners.isEmpty()) {
            client?.close()
            client = null
        }
    }

    /** An activity came on the screen, or went off it. Mail that comes while one is there is told by its list alone. */
    fun shown(on: Boolean) {
        shown.addAndGet(if (on) 1 else -1)
    }
}
