package app.mailmind.android

import android.app.Application
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import app.mailmind.core.CoreRefusal
import app.mailmind.core.MailList
import app.mailmind.core.RowName
import app.mailmind.core.RowsShown
import app.mailmind.core.Session
import app.mailmind.core.ViewAnswer
import app.mailmind.core.buildFixture
import app.mailmind.core.fixtureKey
import java.io.File

/** The scrolling demo: the list of a fictional mailbox, every address at example.test, made on first launch. */
internal class DemoModel(application: Application) : AndroidViewModel(application) {
    // Made on the list's own thread, as the list first asks something of it: making it writes the disk.
    private val mailbox = lazy { DemoMailbox.open(application.filesDir) }

    @Volatile
    private var left = false

    // A first launch may still be making the mailbox as the app is left. Whichever comes last closes it.
    val list = MailListModel({ mailbox.value.also { if (left) it.close() } })

    init {
        list.open(MailList.Inboxes(grouped = false, only = null))
    }

    override fun onCleared() {
        left = true
        list.end()
        if (mailbox.isInitialized()) mailbox.value.close()
    }
}

/** A store alone, with no mail server behind it, so nothing changes what its lists hold. */
private class DemoMailbox(private val session: Session) : MailViews, AutoCloseable {
    override fun openList(list: MailList, keep: RowName?, shown: RowsShown) = said { session.openList(list, shown) }
    override fun showRows(view: UInt, shown: RowsShown) = said { session.showRows(view, shown) }
    override fun hearChange(view: UInt, keep: RowName?) = ViewAnswer(batch = null, counts = null)
    override fun closeView(view: UInt) = said { session.closeView(view) }
    override fun close() = session.close()

    companion object {
        private const val TAG = "MailMind"
        private const val MESSAGES = 100_000u

        // One at a time: a mailbox still being made as the app was left may be asked for again before it is done.
        @Synchronized
        fun open(files: File): DemoMailbox = try {
            said {
                val database = File(files, "demo-inbox.db")
                val ready = File(files, "demo-inbox.ready")
                if (!ready.exists()) {
                    // A first launch cut short leaves half a mailbox. It is fictional, so it is made again whole.
                    for (suffix in listOf("", "-wal", "-shm", "-journal")) File(files, database.name + suffix).delete()
                    buildFixture(database.path, MESSAGES)
                    ready.createNewFile()
                }
                DemoMailbox(Session.open(database.path, fixtureKey()))
            }
        } catch (problem: MailProblem) {
            throw problem
        } catch (missing: LinkageError) {
            // JNA loads the core when the bindings are first used: a missing library surfaces here, and so does
            // one that will not link (a symbol the device lacks). The log says which, as the screen cannot.
            Log.e(TAG, "The core did not load", missing)
            throw MailProblem("The core is not in this build. Run `just android build`.")
        } catch (failure: Exception) {
            // Only the demo is made here, and its mail is fictional, so the trace may be logged whole.
            Log.e(TAG, "The demo mailbox could not be made", failure)
            throw MailProblem("The demo mailbox could not be made.")
        }

        /** `call`, its refusal in words for the screen. The core never puts a person's data in one. */
        private fun <T> said(call: () -> T): T = try {
            call()
        } catch (refusal: CoreRefusal) {
            throw when (refusal) {
                is CoreRefusal.KeyDoesNotFit -> MailProblem("The key does not open this mailbox.")
                is CoreRefusal.NotFound -> MailProblem("Not found: ${refusal.what}.", status = 404)
                is CoreRefusal.Invalid -> MailProblem("Not valid: ${refusal.detail}.")
                is CoreRefusal.Storage -> MailProblem("The mailbox could not be read: ${refusal.detail}.")
            }
        }
    }
}
