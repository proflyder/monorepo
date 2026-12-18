package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.FakeClock
import dev.proflyder.home.feature.music.FakePlayerClient
import dev.proflyder.home.feature.music.MusicFakes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PollingMusicPlayerTest {
    private val client = FakePlayerClient()
    private val clock = FakeClock()
    private val foreground = MutableStateFlow(true)

    private fun TestScope.player(): PollingMusicPlayer = PollingMusicPlayer(client, foreground, clock, backgroundScope)

    @Test
    fun pollingFollowsForegroundAndActivity() {
        val policy = MusicPollPolicy()
        assertEquals(1.seconds, policy.period(true, PlayerActivity.PLAYING))
        assertEquals(5.seconds, policy.period(true, PlayerActivity.IDLE))
        assertEquals(5.seconds, policy.period(false, PlayerActivity.PLAYING))
        assertEquals(15.seconds, policy.period(false, PlayerActivity.PAUSED))
        assertNull(policy.period(false, PlayerActivity.IDLE))
    }

    @Test
    fun theFirstTickLoadsThePlayer() = runTest {
        val player = player()
        runCurrent()
        assertEquals(MusicFakes.playing, player.state.value.player)
        assertTrue(player.state.value.active)
        advanceTimeBy(2_500)
        assertEquals(4, client.loads)
    }

    @Test
    fun aFailureKeepsTheLastPlayer() = runTest {
        val player = player()
        runCurrent()
        client.next = Outcome.Failure(RemoteFailure.Timeout)
        player.refresh()
        runCurrent()
        assertEquals(MusicFakes.playing, player.state.value.player)
        assertEquals(RemoteFailure.Timeout, player.state.value.failure)
    }

    @Test
    fun aCommandIsAppliedOptimisticallyAndSent() = runTest {
        val player = player()
        runCurrent()
        client.next = Outcome.Success(MusicFakes.playing.copy(status = PlaybackStatus.PAUSED))
        player.send(PlayerCommand.PlayPause)
        assertEquals(PlaybackStatus.PAUSED, player.state.value.player?.status)
        assertEquals(listOf<PlayerCommand>(PlayerCommand.PlayPause), client.sent)
    }

    @Test
    fun inTheBackgroundAnIdlePlayerIsNotPolled() = runTest {
        client.next = Outcome.Success(MusicFakes.idle)
        foreground.value = false
        player()
        advanceTimeBy(60_000)
        assertEquals(0, client.loads)
        foreground.value = true
        runCurrent()
        assertEquals(1, client.loads)
    }
}
