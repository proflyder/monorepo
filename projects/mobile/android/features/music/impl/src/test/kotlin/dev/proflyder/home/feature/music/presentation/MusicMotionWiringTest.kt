package dev.proflyder.home.feature.music.presentation

import android.os.Looper
import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.FakeClock
import dev.proflyder.home.feature.music.FakeCovers
import dev.proflyder.home.feature.music.FakeMotionClient
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class MusicMotionWiringTest {
    private val player = StaticPlayer(PlayerState(loading = false, player = MusicFakes.playing))
    private val frames = MotionPacket(MotionKind.FRAMES, epoch = 1, seq = 0, ByteArray(MotionPacket.CONTROLS * FRAMES))
    private val client = FakeMotionClient(listOf(frames))
    private val sheets = PlayerSheetState()

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun stationFramesReachTheBulbOnlyWhileTheHeroIsShown() {
        val viewModel = MusicViewModel(player, FakeCovers(), FakeClock(), Dispatchers.Unconfined, client, sheets)
        idle()
        assertEquals(0, client.opened)
        viewModel.dispatch(MusicIntent.HeroShown(true))
        idle()
        assertEquals(1, client.opened)
        assertEquals(FRAMES, viewModel.motion.buffered)
        viewModel.dispatch(MusicIntent.HeroShown(false))
        idle()
        assertEquals(0, viewModel.motion.buffered)
    }

    @Test
    fun thePausedPlayerDoesNotStream() {
        player.state.value = PlayerState(loading = false, player = MusicFakes.playing.copy(status = PlaybackStatus.PAUSED))
        val viewModel = MusicViewModel(player, FakeCovers(), FakeClock(), Dispatchers.Unconfined, client, sheets)
        viewModel.dispatch(MusicIntent.HeroShown(true))
        idle()
        assertEquals(0, client.opened)
    }

    @Test
    fun theMiniPlayerAndTheScreenShareTheSheet() {
        val viewModel = MusicViewModel(player, FakeCovers(), FakeClock(), Dispatchers.Unconfined, client, sheets)
        val mini = MiniPlayerViewModel(player, FakeCovers(), sheets)
        mini.dispatch(MiniPlayerIntent.TabShown("music"))
        mini.dispatch(MiniPlayerIntent.Open)
        idle()
        assertEquals(PlayerSheet.EXPANDED, viewModel.state.value.sheet)
        assertEquals(false, mini.state.value.visible)
        viewModel.dispatch(MusicIntent.Collapse)
        idle()
        assertEquals(true, mini.state.value.visible)
    }

    @Test
    fun tappingTheMiniPlayerOnAnotherTabOnlyExpandsTheOverlay() {
        val mini = MiniPlayerViewModel(player, FakeCovers(), sheets)
        mini.dispatch(MiniPlayerIntent.TabShown("home"))
        mini.dispatch(MiniPlayerIntent.Open)
        idle()
        assertEquals(PlayerSheet.EXPANDED, sheets.sheet.value)
        assertEquals(true, mini.state.value.visible)
    }

    @Test
    fun aFailedMiniPlayerCommandIsReported() {
        val mini = MiniPlayerViewModel(player, FakeCovers(), sheets)
        player.sendResult = Outcome.Failure(RemoteFailure.Timeout)
        mini.dispatch(MiniPlayerIntent.Next)
        idle()
        val event = runBlocking { withTimeoutOrNull(EVENT_TIMEOUT_MS) { mini.events.first() } }
        assertEquals(MiniPlayerEvent.CommandFailed(RemoteFailure.Timeout), event)
    }

    @Test
    fun stoppingPlaybackCollapsesAnExpandedOverlay() {
        val viewModel = MusicViewModel(player, FakeCovers(), FakeClock(), Dispatchers.Unconfined, client, sheets)
        viewModel.dispatch(MusicIntent.Expand)
        idle()
        assertEquals(PlayerSheet.EXPANDED, sheets.sheet.value)
        player.state.value = PlayerState(loading = false, player = MusicFakes.idle)
        idle()
        assertEquals(PlayerSheet.COLLAPSED, sheets.sheet.value)
        assertEquals(PlayerSheet.COLLAPSED, viewModel.state.value.sheet)
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private class StaticPlayer(initial: PlayerState) : MusicPlayer {
        override val state = MutableStateFlow(initial)
        override val artwork: StateFlow<Artwork?> = MutableStateFlow(null)

        var sendResult: Outcome<Unit> = Outcome.Success(Unit)

        override fun refresh() = Unit

        override suspend fun send(command: PlayerCommand): Outcome<Unit> = sendResult
    }

    private companion object {
        const val FRAMES = 12
        const val EVENT_TIMEOUT_MS = 1_000L
    }
}
