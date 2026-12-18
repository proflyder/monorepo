package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MusicUiMappingTest {
    private fun state(player: StationPlayer?, failure: RemoteFailure? = null) =
        PlayerState(loading = false, player = player, failure = failure, anchoredAtNanos = 0)

    @Test
    fun everyPlayerStateHasOneMode() {
        assertEquals(MusicMode.LOADING, modeOf(PlayerState()))
        assertEquals(MusicMode.OFFLINE, modeOf(state(MusicFakes.playing, RemoteFailure.Timeout)))
        assertEquals(MusicMode.NOT_CONFIGURED, modeOf(state(StationPlayer())))
        assertEquals(MusicMode.STATION_UNAVAILABLE, modeOf(state(MusicFakes.idle.copy(status = PlaybackStatus.UNAVAILABLE))))
        assertEquals(MusicMode.IDLE, modeOf(state(MusicFakes.idle)))
        assertEquals(MusicMode.PLAYING, modeOf(state(MusicFakes.playing)))
        assertEquals(MusicMode.PLAYING, modeOf(state(MusicFakes.playing.copy(status = PlaybackStatus.PAUSED))))
    }

    @Test
    fun progressAdvancesWhilePlayingAndFollowsTheDrag() {
        val playing = state(MusicFakes.playing)
        assertEquals(65_000L, musicUiState(playing, null, UserDrag(), nowNanos = 3_000_000_000).progress.positionMs)
        assertEquals(10_000L, musicUiState(playing, null, UserDrag(seekMs = 10_000), 3_000_000_000).progress.positionMs)
        assertEquals(80, musicUiState(playing, null, UserDrag(volume = 80), 0).volume.level)
    }

    @Test
    fun staleArtworkIsNotShown() {
        val playing = state(MusicFakes.playing)
        assertNull(musicUiState(playing, Artwork("old", byteArrayOf(1)), UserDrag(), 0).artwork)
        assertEquals("a1", musicUiState(playing, Artwork("a1", byteArrayOf(1)), UserDrag(), 0).artwork?.version)
    }
}
