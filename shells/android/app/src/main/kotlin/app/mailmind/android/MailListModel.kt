package app.mailmind.android

import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.mailmind.core.FolderSync
import app.mailmind.core.LeftOut
import app.mailmind.core.MailList
import app.mailmind.core.MessageCopy
import app.mailmind.core.MessageRow
import app.mailmind.core.OpenedList
import app.mailmind.core.RowName
import app.mailmind.core.RowsShown
import app.mailmind.core.ViewAnswer
import app.mailmind.core.ViewBatch
import app.mailmind.core.mostRowsShown
import java.util.concurrent.Executors

/** What holds lists as views: the core in this process, or a demo's store alone. Each call blocks until answered. */
internal interface MailViews {
    fun openList(list: MailList, keep: RowName?, shown: RowsShown): OpenedList
    fun showRows(view: UInt, shown: RowsShown): ViewAnswer
    fun hearChange(view: UInt, keep: RowName?): ViewAnswer
    fun closeView(view: UInt)
}

/**
 * The list on the screen, held as the core's view: the rows the view says to hold, by place, and no others. The screen
 * says which places it shows, events say that the list may have changed, and the view answers with the rows lacking.
 *
 * The view and the rows here line up only while every answer is taken in turn, so one call is asked at a time, and a
 * view that no longer answers for these rows is opened again where the screen is. Calls run on threads of the model's
 * own, more than one because opening a folder may wait on its mail server, which the next list must not wait for.
 * Everything else here happens on the main thread.
 *
 * `views` is called on those threads. `reading` is the row open in the reader, and `onAnswer` runs after each answer
 * that says how the list stands now.
 */
internal class MailListModel(
    private val views: () -> MailViews,
    private val reading: () -> RowName? = { null },
    private val onAnswer: () -> Unit = {},
) {
    /** The list this is of; none before the first is opened. */
    var of by mutableStateOf<MailList?>(null)
        private set

    /** Rows in the whole list. */
    var total by mutableIntStateOf(0)
        private set

    /** The rows held, by place. A place without one shows a placeholder until the core sends it. */
    var rows by mutableStateOf<Map<Int, MessageRow>>(emptyMap())
        private set

    /** Rows a command is taking off the list. The core may still list them, and the screen leaves them out. */
    var leaving by mutableStateOf<Set<MessageCopy>>(emptySet())
        private set

    /** Whether the person waits for the list to be opened: they asked for that, or it shows nothing meanwhile. */
    var opening by mutableStateOf(false)
        private set

    /** How the reading of the list's folder from its server went; none until that is known. */
    var sync by mutableStateOf<FolderSync?>(null)
        private set

    /** What the list holds none of, of what a person puts aside; none until it is open. */
    var leavesOut by mutableStateOf<LeftOut?>(null)
        private set

    /** Why the list could not be read, in words for the screen. The rows it had stay. */
    var problem by mutableStateOf<String?>(null)
        private set

    /** Where the list is scrolled. It is here so that the list stands where it was once the reader closes. */
    var scroll by mutableStateOf(LazyListState())
        private set

    private val main = Handler(Looper.getMainLooper())
    private val threads = Executors.newCachedThreadPool()
    private var ended = false

    private var view: UInt? = null
    private var asking = false
    private var openings = 0 // an answer asked for before the last opening is of a view let go
    private var shown = FIRST_SHOWN
    private var served = FIRST_SHOWN // the window the view last answered for
    private var changed = false
    private var stopped = false // its folder's reading was heard to fail since the list was last asked to open
    private val gone = mutableSetOf<MessageCopy>() // of `leaving`, those the core took

    /** Show a list, from its top. */
    fun open(list: MailList) {
        of = list
        total = 0
        rows = emptyMap()
        sync = null
        leavesOut = null
        problem = null
        scroll = LazyListState()
        shown = FIRST_SHOWN
        reopen()
    }

    /** Open the same list again where the screen is, as a person asks, which also reads a folder that could not be read. */
    fun reopen() {
        opening = true
        openAgain()
    }

    private fun openAgain() {
        view?.let(::letGo)
        view = null
        openings += 1
        asking = false
        next()
    }

    /** The list opens again by itself, which nobody waits for but where it has nothing to show and does not say why. */
    private fun follow() {
        opening = opening || total == 0 && sync != FolderSync.SYNCING
        openAgain()
    }

    /** The screen shows `count` places from `first`. */
    fun show(first: Int, count: Int) {
        if (total == 0) return
        shown = RowsShown(first.toUInt(), count.toUInt())
        next()
    }

    /**
     * The list may have changed. One without a view, as opening it was refused, is opened again, and so is one whose
     * folder is still being read: only an opening says how that goes. A folder that could not be read has a view,
     * which hears: only a person has it read again.
     */
    fun hear() {
        changed = true
        next()
    }

    /**
     * A folder was read from its server, which the list hears, or could not be. Nothing is asked for one that could
     * not: opening the list reads the folder again, which for a server that keeps refusing would go on for ever.
     */
    fun synced(account: String, folder: String, ok: Boolean) {
        if (ok) return hear()
        val list = of
        val itsOwn = list is MailList.Folder && list.account == account && list.folder == folder
        if (!itsOwn && !(list is MailList.Inboxes && folder == INBOX)) return
        stopped = true
        sync = sync?.let(::ended)
    }

    /** How a list's reading stands once its folder's has failed: every account's Inbox shows what the others have. */
    private fun ended(sync: FolderSync) = when (sync) {
        FolderSync.SYNCING -> if (of is MailList.Folder) FolderSync.FAILED else FolderSync.DONE
        FolderSync.CATCHING_UP -> FolderSync.DONE
        else -> sync
    }

    /** Take rows off the screen as a command is asked, before it is answered. */
    fun leave(copies: Collection<MessageCopy>) {
        leaving += copies
    }

    /**
     * That command was answered. Rows the core `took` stay out until the list has heard so, and show again where it
     * still holds them then. Where the core refused, all of them do at once.
     */
    fun answered(copies: Collection<MessageCopy>, took: Boolean) {
        if (took) gone += copies else leaving -= copies
        hear()
    }

    /** Ask nothing more. Whoever holds the views lets go of them. */
    fun end() {
        ended = true
        threads.shutdown()
    }

    /** Ask the next thing the list needs, if nothing is on its way. */
    private fun next() {
        val list = of ?: return
        if (asking || ended) return
        val view = view
        val window = shown
        val hears = changed
        // A search holds the row open in the reader where it stands: found by `is:unread`, it stays as it is read.
        val keep = if (list is MailList.Search) reading() else null
        changed = false
        when {
            hears && view != null && (sync == FolderSync.SYNCING || sync == FolderSync.CATCHING_UP) -> follow()
            view == null -> {
                stopped = false
                ask({ openList(list, keep, few(window)) }, late = { letGo(it.view) }) { opened(it, window) }
            }
            hears -> ask({ hearChange(view, keep) }) { take(it.batch) }
            window != served -> ask({ showRows(view, few(window)) }) {
                served = window
                take(it.batch)
            }
        }
    }

    /** One call, on a thread of its own. An answer that comes after the list was opened again goes to `late`. */
    private fun <T> ask(call: MailViews.() -> T, late: (T) -> Unit = {}, taken: (T) -> Unit) {
        asking = true
        val opening = openings
        val settled = gone.toSet()
        threads.execute {
            val answer = runCatching { views().call() }
            main.post {
                when {
                    ended -> Unit // the views go with what holds them
                    opening != openings -> answer.onSuccess(late)
                    else -> {
                        asking = false
                        answer.onSuccess {
                            problem = null
                            taken(it)
                            leaving -= settled
                            gone -= settled
                            if (!changed) onAnswer() // else what it answers with is already out of date
                            next()
                        }.onFailure(::refused)
                    }
                }
            }
        }
    }

    private fun opened(answer: OpenedList, window: RowsShown) {
        view = answer.view
        served = window
        // Where the reading of its folder failed while the answer was on its way, one that says it goes on is too old.
        sync = if (stopped) ended(answer.sync) else answer.sync
        leavesOut = answer.leavesOut
        opening = false
        staysAtTop()
        rows = emptyMap()
        rows = placed(answer.batch).orEmpty()
        total = answer.batch.total.toInt()
    }

    private fun take(batch: ViewBatch?) {
        if (batch == null) return
        val placed = placed(batch) ?: return follow()
        if (batch.moved != null) staysAtTop()
        rows = placed
        total = batch.total.toInt()
    }

    /** At its very top a list shows mail as it comes, rather than hold the row that was first where it was. */
    private fun staysAtTop() {
        if (scroll.firstVisibleItemIndex == 0 && scroll.firstVisibleItemScrollOffset == 0) scroll.requestScrollToItem(0)
    }

    /**
     * The rows held once `batch` is taken: those it sent, and those held before, at the places it moves them to where
     * the list changed. None where a place it says to hold would lack its row: the view and these rows have parted.
     */
    private fun placed(batch: ViewBatch): Map<Int, MessageRow>? {
        val first = batch.heldFirst.toInt()
        val places = first until first + batch.heldCount.toInt()
        val next = HashMap<Int, MessageRow>()
        val moved = batch.moved
        if (moved == null) {
            for (place in places) rows[place]?.let { next[place] = it }
        } else {
            for (run in moved) for (i in 0 until run.count.toInt()) {
                rows[run.from.toInt() + i]?.let { next[run.to.toInt() + i] = it }
            }
        }
        for (range in batch.ranges) range.rows.forEachIndexed { i, row -> next[range.first.toInt() + i] = row }
        return next.takeIf { places.all(it::containsKey) }
    }

    /** Nothing is asked again at once: the list next asks as it scrolls or hears a change, or as a person says. */
    private fun refused(failure: Throwable) {
        if (view != null && failure is MailProblem && failure.status == NOT_FOUND) return follow()
        problem = (failure as? MailProblem)?.message ?: "This list could not be read."
        opening = false
        changed = true // what it failed to hear is still to be heard
    }

    private fun letGo(view: UInt) {
        // One the core already let go is refused, and there is nothing left to do for it.
        if (!ended) threads.execute { runCatching { views().closeView(view) } }
    }

    /** A window no wider than the core shows at once: it refuses more. */
    private fun few(window: RowsShown) = window.copy(count = minOf(window.count, mostRowsShown()))

    private companion object {
        val FIRST_SHOWN = RowsShown(0u, 50u)
        const val NOT_FOUND = 404
        const val INBOX = "INBOX"
    }
}
