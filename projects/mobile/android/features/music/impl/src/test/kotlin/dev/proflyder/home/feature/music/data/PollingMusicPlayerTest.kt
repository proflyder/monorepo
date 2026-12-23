package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.FakeClock
import dev.proflyder.home.feature.music.FakePlayerClient
import dev.proflyder.home.feature.music.MusicFakes
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PollingMusicPlayerTest {
    private val client = FakePlayerClient()
    private val clock = FakeClock()
    private val foreground = MutableStateFlow(true)
    private val allowed = MutableStateFlow(true)

    private fun TestScope.player(): PollingMusicPlayer = PollingMusicPlayer(client, foreground, allowed, clock, backgroundScope)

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
    fun aResponseSlowerThanThePollPeriodStillUpdatesThePlayer() = runTest {
        val player = player()
        runCurrent()
        client.latency = 1_500.milliseconds
        client.next = Outcome.Success(MusicFakes.playing.copy(title = "Next track"))
        advanceTimeBy(5_000)
        assertEquals("Next track", player.state.value.player?.title)
    }

    @Test
    fun aResponseOlderThanACommandDoesNotUndoIt() = runTest {
        val player = player()
        runCurrent()
        client.latency = 1_500.milliseconds
        advanceTimeBy(1_100)
        player.send(PlayerCommand.PlayPause)
        client.next = Outcome.Success(MusicFakes.paused)
        advanceTimeBy(1_600)
        assertEquals(PlaybackStatus.PAUSED, player.state.value.player?.status)
    }

    @Test
    fun artworkThatFailedToLoadIsRetriedWhileTheTrackPlays() = runTest {
        client.artworkFailures = 2
        val player = player()
        runCurrent()
        assertNull(player.artwork.value)
        advanceTimeBy(3_100)
        assertEquals("a1", player.artwork.value?.version)
        advanceTimeBy(60_000)
        assertEquals(3, client.artworkLoads)
    }

    @Test
    fun aPhoneWithoutTheHomeModuleDoesNotPoll() = runTest {
        val player = player()
        runCurrent()
        assertTrue(player.state.value.active)
        val loads = client.loads
        allowed.value = false
        advanceTimeBy(60_000)
        player.refresh()
        runCurrent()
        assertEquals(loads, client.loads)
        assertFalse(player.state.value.active)
        allowed.value = true
        runCurrent()
        assertTrue(player.state.value.active)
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
