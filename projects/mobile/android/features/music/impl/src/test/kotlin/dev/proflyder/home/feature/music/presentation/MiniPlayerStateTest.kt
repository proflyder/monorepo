package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.data.expecting
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MiniPlayerStateTest {
    private val playing = PlayerState(loading = false, player = MusicFakes.playing)

    @Test
    fun theMiniPlayerShowsOnEveryTabWhileSomethingPlays() {
        val home = miniPlayerUiState(playing, null, "control")
        assertTrue(home.visible)
        assertTrue(home.playing)
        assertEquals("Midnight City", home.title)
        assertTrue(miniPlayerUiState(playing, null, "music").visible)
    }

    @Test
    fun theExpandedPlayerReplacesTheMiniPlayerOnlyOnTheMusicTab() {
        assertFalse(miniPlayerUiState(playing, null, "music", PlayerSheet.EXPANDED).visible)
        assertTrue(miniPlayerUiState(playing, null, "control", PlayerSheet.EXPANDED).visible)
    }

    @Test
    fun theMiniPlayerHidesWhenIdleOrOffline() {
        assertFalse(miniPlayerUiState(PlayerState(loading = false, player = MusicFakes.idle), null, "control").visible)
        assertFalse(miniPlayerUiState(playing.copy(failure = RemoteFailure.Timeout), null, "control").visible)
    }

    @Test
    fun pauseKeepsTheMiniPlayerWithThePausedTrackAndPlayResumesIt() {
        val paused = PlayerState(loading = false, player = MusicFakes.playing.expecting(PlayerCommand.PlayPause, 62_000))
        val shown = miniPlayerUiState(paused, null, "control")
        assertTrue(shown.visible)
        assertFalse(shown.playing)
        assertEquals("Midnight City", shown.title)

        val resumed = paused.copy(player = paused.player?.expecting(PlayerCommand.PlayPause, 62_000))
        assertTrue(miniPlayerUiState(resumed, null, "control").playing)
    }
}
