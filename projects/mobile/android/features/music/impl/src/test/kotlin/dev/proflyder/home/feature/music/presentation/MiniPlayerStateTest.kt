package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MiniPlayerStateTest {
    private val playing = PlayerState(loading = false, player = MusicFakes.playing)

    @Test
    fun theMiniPlayerShowsOnOtherTabsWhileSomethingPlays() {
        val home = miniPlayerUiState(playing, null, "control")
        assertTrue(home.visible)
        assertTrue(home.playing)
        assertEquals("Midnight City", home.title)
        assertFalse(miniPlayerUiState(playing, null, "music").visible)
    }

    @Test
    fun theMiniPlayerHidesWhenIdleOrOffline() {
        assertFalse(miniPlayerUiState(PlayerState(loading = false, player = MusicFakes.idle), null, "control").visible)
        assertFalse(miniPlayerUiState(playing.copy(failure = RemoteFailure.Timeout), null, "control").visible)
    }
}
