package dev.proflyder.home.core.data

import dev.proflyder.home.core.model.RemoteFailure
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ListLoadStateTest {
    @Test
    fun softRefreshKeepsTheIndicatorAndFailureIsReported() {
        val idle = ListLoadState(refreshing = false)
        assertFalse(idle.after(LoadStep.Started(RefreshMode.SOFT)).refreshing)
        assertTrue(idle.after(LoadStep.Started(RefreshMode.HARD)).refreshing)
        val failed = idle.after(LoadStep.Failed(RemoteFailure.Timeout))
        assertEquals(RemoteFailure.Timeout, failed.failure)
        assertNull(failed.after(LoadStep.Started(RefreshMode.SOFT)).failure)
    }
}
