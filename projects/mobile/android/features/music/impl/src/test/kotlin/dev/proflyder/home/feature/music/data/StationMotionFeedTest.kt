package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket
import dev.proflyder.home.core.runtime.Backoff
import dev.proflyder.home.feature.music.FakeMotionClient
import java.io.IOException
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class StationMotionFeedTest {
    private val packet = MotionPacket(MotionKind.IDLE, epoch = 1, seq = 0)

    @Test
    fun theStreamOpensOnlyWhileWanted() = runTest(UnconfinedTestDispatcher()) {
        val client = FakeMotionClient(listOf(packet))
        val wanted = MutableStateFlow(false)
        val received = mutableListOf<MotionPacket>()
        val job = StationMotionFeed(client, BACKOFF).packets(wanted).onEach { received += it }.launchIn(backgroundScope)
        runCurrent()
        assertEquals(0, client.opened)
        wanted.value = true
        runCurrent()
        assertEquals(1, client.opened)
        assertEquals(listOf(packet), received)
        wanted.value = false
        advanceTimeBy(BACKOFF.max * 4)
        assertEquals(1, client.opened)
        job.cancel()
    }

    @Test
    fun aDroppedStreamReconnects() = runTest(UnconfinedTestDispatcher()) {
        val client = FakeMotionClient(emptyList(), failure = IOException("reset"))
        StationMotionFeed(client, BACKOFF).packets(MutableStateFlow(true)).launchIn(backgroundScope)
        runCurrent()
        advanceTimeBy(BACKOFF.max * 3)
        runCurrent()
        assertEquals(true, client.opened >= 3)
    }

    private companion object {
        val BACKOFF = Backoff(initial = 10.milliseconds, max = 40.milliseconds)
    }
}
