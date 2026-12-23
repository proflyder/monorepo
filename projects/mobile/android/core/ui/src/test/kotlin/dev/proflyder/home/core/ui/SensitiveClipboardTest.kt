package dev.proflyder.home.core.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.SystemClock
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowClipboardManager

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SensitiveClipboardTest {
    private fun clipboard(): ClipboardManager =
        RuntimeEnvironment.getApplication().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    @Test
    fun aCopiedValueClearsAfterThirtySeconds() = runTest {
        val clipboard = clipboard()
        val copier = SensitiveClipboard(RuntimeEnvironment.getApplication(), LABEL, TestScope(testScheduler))

        copier.copy("s3cret")
        assertEquals("s3cret", clipboard.primaryClip?.getItemAt(0)?.text?.toString())

        advanceTimeBy(30_001)
        runCurrent()

        assertNull(clipboard.primaryClip)
    }

    @Test
    fun aCopyOrderedTwiceKeepsOnlyTheLatestForTheSameWindow() = runTest {
        val clipboard = clipboard()
        val copier = SensitiveClipboard(RuntimeEnvironment.getApplication(), LABEL, TestScope(testScheduler))

        copier.copy("first")
        advanceTimeBy(20_000)
        copier.copy("second")
        advanceTimeBy(20_000)
        runCurrent()

        assertEquals("second", clipboard.primaryClip?.getItemAt(0)?.text?.toString())
    }

    @Test
    @Config(sdk = [35], shadows = [UnreadableClipboard::class])
    fun aClipThatCannotBeReadIsClearedAnyway() = runTest {
        val copier = SensitiveClipboard(RuntimeEnvironment.getApplication(), LABEL, TestScope(testScheduler))
        copier.copy("s3cret")
        advanceTimeBy(30_001)
        runCurrent()

        assertFalse(clipboard().hasPrimaryClip())
    }

    @Test
    fun aClipCopiedByTheUserLaterStaysAndIsNotReportedAsCleared() = runTest {
        val copier = SensitiveClipboard(RuntimeEnvironment.getApplication(), LABEL, TestScope(testScheduler))
        var cleared = 0
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { copier.cleared.collect { cleared += 1 } }

        copier.copy("s3cret")
        clipboard().setPrimaryClip(ClipData.newPlainText(LABEL, "mine"))
        advanceTimeBy(30_001)
        runCurrent()
        assertEquals("mine", clipboard().primaryClip?.getItemAt(0)?.text?.toString())
        assertEquals(0, cleared)

        copier.copy("s3cret")
        advanceTimeBy(30_001)
        runCurrent()
        assertEquals(1, cleared)
    }

    @Test
    fun anOverdueClearRunsWhenTheAppReturns() = runTest {
        val returns = MutableSharedFlow<Unit>()
        val copier = SensitiveClipboard(RuntimeEnvironment.getApplication(), LABEL, TestScope(testScheduler), returns)
        copier.copy("s3cret")
        runCurrent()

        returns.emit(Unit)
        runCurrent()
        assertTrue(clipboard().hasPrimaryClip())

        SystemClock.setCurrentTimeMillis(SystemClock.uptimeMillis() + 31_000)
        returns.emit(Unit)
        runCurrent()
        assertFalse(clipboard().hasPrimaryClip())
    }

    @Implements(ClipboardManager::class)
    class UnreadableClipboard : ShadowClipboardManager() {
        @Implementation
        override fun getPrimaryClip(): ClipData? = null
    }

    private companion object {
        const val LABEL = "label"
    }
}
