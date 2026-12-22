package app.mailmind.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.mailmind.core.CoreEvent
import app.mailmind.core.HostProblem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith

/** The process's one engine, over the app's own mail, which holds no account here. */
@RunWith(AndroidJUnit4::class)
class MailEngineTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun activitiesShareTheEngineAndTheLastToLeaveClosesIt() {
        val first: (CoreEvent) -> Unit = {}
        val second: (CoreEvent) -> Unit = {}
        val engine = MailEngine.join(context, first)
        assertSame(engine, MailEngine.join(context, second))
        assertThrows(HostProblem.NotOpened::class.java) { MailClient.open(context) }

        MailEngine.leave(first)
        assertEquals(emptyList<MailAccount>(), engine.accounts())
        MailEngine.leave(second)

        // It has closed by now, so its mail opens again at once.
        val next = MailEngine.join(context, first)
        assertNotSame(engine, next)
        assertEquals(emptyList<MailAccount>(), next.accounts())
        MailEngine.leave(first)
    }
}
