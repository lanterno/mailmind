package app.mailmind.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.mailmind.core.FolderSync
import app.mailmind.core.LeftOut
import app.mailmind.core.MailList
import app.mailmind.core.MessageCopy
import app.mailmind.core.OpenedList
import app.mailmind.core.RowName
import app.mailmind.core.RowsShown
import app.mailmind.core.ViewAnswer
import app.mailmind.core.ViewBatch
import app.mailmind.core.mostRowsShown
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith

/** What the list on the screen makes of what its view answers and refuses. A test scripts the view in the core's place. */
@RunWith(AndroidJUnit4::class)
class MailListModelTest {
    private val views = Scripted()
    private val list = onMain { MailListModel({ views }) }

    @After
    fun end() = onMain { list.end() }

    @Test
    fun aListThatLostItsViewIsOpenedAgainByTheNextEvent() {
        open(PROJECTS)
        views.refusal = MailProblem("This list has changed since it opened.", status = 404)
        onMain { list.hear() }
        until("its opening again is refused") { list.problem != null }
        assertEquals("the rows it had", 3, onMain { list.total })
        views.refusal = null
        views.total = 4
        onMain { list.hear() }
        until("it is open again") { list.total == 4 && list.problem == null }
    }

    @Test
    fun aReadThatFailedOpensNoList() {
        views.refusal = MailProblem("MailMind could not complete the request.", status = 500)
        onMain { list.open(PROJECTS) }
        until("its opening is refused") { list.problem != null }
        views.refusal = null
        onMain { list.synced(ADA, "Projects", ok = false) }
        Thread.sleep(200) // time enough for an opening that it should not ask for
        assertEquals("opened by a person alone", 1, views.opens.get())
        onMain { list.synced(ADA, "Projects", ok = true) }
        until("one that went well opens it") { list.total == 3 && list.problem == null }
    }

    @Test
    fun aListWhoseFolderIsStillBeingReadIsOpenedAgainAsItIsRead() {
        views.syncs += listOf(FolderSync.SYNCING, FolderSync.SYNCING)
        val answers = CountDownLatch(1)
        views.waits = answers
        onMain {
            list.open(INBOXES)
            list.synced(ADA, "INBOX", ok = true) // heard while the answer that says it goes on is on its way
        }
        answers.countDown()
        until("opened again, it says another account's goes on") { views.opens.get() == 2 && list.total == 3 }
        assertEquals(FolderSync.SYNCING, onMain { list.sync })
        onMain { list.synced(BEA, "INBOX", ok = true) }
        until("the last one was read") { list.sync == FolderSync.DONE }
        assertEquals(3, views.opens.get())
        onMain { list.hear() }
        until("read, it hears its view") { views.hears.get() == 1 }
        assertEquals("in place of an opening", 3, views.opens.get())
    }

    @Test
    fun aReadThatFailedIsNotForgottenForAnOlderAnswer() {
        for ((which, name, end) in listOf(
            Triple(PROJECTS, "Projects", FolderSync.FAILED),
            Triple(INBOXES, "INBOX", FolderSync.DONE), // it shows what the other accounts have
        )) {
            views.syncs += FolderSync.SYNCING
            val answers = CountDownLatch(1)
            views.waits = answers
            onMain {
                list.open(which)
                list.synced(ADA, name, ok = false)
            }
            answers.countDown()
            until("it is open") { list.total == 3 }
            assertEquals(end, onMain { list.sync })
        }
        assertEquals("opened by a person alone", 2, views.opens.get())
    }

    @Test
    fun rowsTheCoreTookStayOutUntilTheListHasHeard() {
        open(PROJECTS)
        val (taken, refused) = listOf(MessageCopy(1, "Projects", 1), MessageCopy(2, "Projects", 2))
        views.refusal = MailProblem("MailMind could not complete the request.", status = 500)
        onMain {
            list.leave(listOf(taken, refused))
            list.answered(listOf(refused), took = false)
            list.answered(listOf(taken), took = true)
        }
        until("it could not hear") { list.problem != null }
        assertEquals(setOf(taken), onMain { list.leaving })
        views.refusal = null
        onMain { list.hear() }
        until("it has heard") { list.problem == null && list.leaving.isEmpty() }
    }

    @Test
    fun aReadingBegunBeforeTheAnswerBringsNoRowBack() {
        open(PROJECTS)
        val taken = MessageCopy(1, "Projects", 1)
        val (before, since) = listOf(CountDownLatch(1), CountDownLatch(1))
        views.hearings += listOf(before, since)
        onMain {
            list.leave(listOf(taken))
            list.hear()
            list.answered(listOf(taken), took = true) // while that reading is on its way
        }
        before.countDown()
        until("another is asked for, begun since") { views.hears.get() == 2 }
        assertEquals(setOf(taken), onMain { list.leaving })
        since.countDown()
        until("which says how the list stands") { list.leaving.isEmpty() }
    }

    @Test
    fun ofTheWindowsPassedMeanwhileOnlyTheLastIsAskedFor() {
        open(PROJECTS)
        onMain { for (first in 0..2) list.show(first, 1) }
        until("the last is asked for") { views.shown.lastOrNull() == RowsShown(2u, 1u) }
        assertEquals(listOf(RowsShown(0u, 1u), RowsShown(2u, 1u)), views.shown.toList())
    }

    @Test
    fun noMoreRowsAreAskedForThanTheCoreShowsAtOnce() {
        views.total = 2000
        onMain { list.open(PROJECTS) }
        until("it is open") { list.total == 2000 }
        onMain { list.show(100, 1500) }
        until("its window is asked for") { views.shown.isNotEmpty() }
        assertEquals(listOf(RowsShown(100u, mostRowsShown())), views.shown.toList())
    }

    @Test
    fun aPersonWaitsForTheOpeningTheyAskForAndForNoneTheListMakesByItself() {
        views.syncs += FolderSync.CATCHING_UP
        open(PROJECTS)
        assertFalse(onMain { list.opening })
        for ((asks, waited) in listOf({ list.hear() } to false, { list.reopen() } to true)) {
            views.syncs += FolderSync.CATCHING_UP // so that a change is heard by opening it again
            val opens = views.opens.get()
            val answers = CountDownLatch(1)
            views.waits = answers
            onMain(asks)
            until("it is being opened") { views.opens.get() == opens + 1 }
            assertEquals(waited, onMain { list.opening })
            answers.countDown()
            until("it is open") { !list.opening && list.leavesOut != null }
        }
    }

    /** What holds the views may go on for another activity: an ended list leaves none there, nor one still opening. */
    @Test
    fun aListThatEndsLetsItsViewGo() {
        open(PROJECTS)
        onMain { list.end() }
        until("its view is let go") { views.closes.get() == 1 }
        val answers = CountDownLatch(1)
        views.waits = answers
        onMain {
            val left = MailListModel({ views })
            left.open(PROJECTS)
            left.end()
        }
        answers.countDown()
        until("one that came too late is let go as well") { views.opens.get() == 2 && views.closes.get() == 2 }
    }

    private fun open(which: MailList) {
        onMain { list.open(which) }
        until("it is open") { list.total == 3 }
    }

    private fun <T> onMain(run: () -> T): T {
        var ran: Result<T>? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync { ran = runCatching(run) }
        return checkNotNull(ran).getOrThrow()
    }

    /** Waits for the list, whose calls run on threads of its own and are answered on the main one. */
    private fun until(what: String, met: () -> Boolean) {
        val late = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        while (!onMain(met)) {
            check(System.nanoTime() < late) { "Never so: $what" }
            Thread.sleep(5)
            InstrumentationRegistry.getInstrumentation().waitForIdleSync()
        }
    }

    /**
     * A view of `total` rows that sends none of them, and refuses what it is asked while there is a `refusal`. Each
     * opening says the next of `syncs`, and with none left that the folder was read.
     */
    private class Scripted : MailViews {
        @Volatile var total = 3
        val syncs = ConcurrentLinkedQueue<FolderSync>()
        @Volatile var refusal: MailProblem? = null
        @Volatile var waits: CountDownLatch? = null
        val opens = AtomicInteger()
        val shown = ConcurrentLinkedQueue<RowsShown>()
        val hears = AtomicInteger()
        val hearings = ConcurrentLinkedQueue<CountDownLatch>() // what each hearing waits for before it is answered
        val closes = AtomicInteger()

        private fun batch(): ViewBatch {
            refusal?.let { throw it }
            return ViewBatch(total.toUInt(), heldFirst = 0u, heldCount = 0u, ranges = emptyList(), moved = null)
        }

        override fun openList(list: MailList, keep: RowName?, shown: RowsShown): OpenedList {
            opens.incrementAndGet()
            waits?.await(30, TimeUnit.SECONDS)
            val leavesOut = LeftOut(snoozed = true, muted = true)
            return OpenedList(view = 1u, batch(), syncs.poll() ?: FolderSync.DONE, counts = null, leavesOut)
        }

        override fun showRows(view: UInt, shown: RowsShown): ViewAnswer {
            this.shown += shown
            return ViewAnswer(batch(), counts = null)
        }

        override fun hearChange(view: UInt, keep: RowName?): ViewAnswer {
            hears.incrementAndGet()
            hearings.poll()?.await(30, TimeUnit.SECONDS)
            return ViewAnswer(batch(), counts = null)
        }

        override fun closeView(view: UInt) {
            closes.incrementAndGet()
        }
    }

    private companion object {
        const val ADA = "ada@example.test"
        const val BEA = "bea@example.test"
        val INBOXES = MailList.Inboxes(grouped = false, only = null)
        val PROJECTS = MailList.Folder(ADA, "Projects", grouped = false, only = null)
    }
}
