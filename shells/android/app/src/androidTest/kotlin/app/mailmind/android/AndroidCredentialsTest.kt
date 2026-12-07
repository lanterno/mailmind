package app.mailmind.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AndroidCredentialsTest {
    @Test
    fun credentialIsReadableFromAnotherStoreAndPutNewKeepsTheOriginal() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val firstStore = AndroidCredentials(context)
        val secondStore = AndroidCredentials(context)
        val item = "android-test-${UUID.randomUUID()}"
        try {
            assertNull(secondStore.find(item))
            firstStore.putNew(item, "fictional:first")
            secondStore.putNew(item, "fictional:replacement")
            assertEquals("fictional:first", firstStore.find(item))

            secondStore.put(item, "fictional:replacement")
            assertEquals("fictional:replacement", firstStore.find(item))
            assertTrue(firstStore.delete(item))
            assertFalse(secondStore.delete(item))
            assertNull(secondStore.find(item))
        } finally {
            firstStore.delete(item)
        }
    }
}
