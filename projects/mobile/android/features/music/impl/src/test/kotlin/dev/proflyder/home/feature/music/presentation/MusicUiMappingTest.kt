package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.bulb.ArtworkLook
import dev.proflyder.home.feature.music.bulb.ArtworkPixels
import dev.proflyder.home.feature.music.bulb.BulbScene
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
    fun aMissingPlayerEndpointIsNotConfiguredInsteadOfOffline() {
        val notFound = RemoteFailure.Server(httpStatus = 404, code = ConnectCode.UNKNOWN, message = "404 page not found")
        assertEquals(MusicMode.NOT_CONFIGURED, modeOf(state(null, notFound)))
        assertEquals(MusicMode.NOT_CONFIGURED, modeOf(state(null, notFound.copy(httpStatus = 200, code = ConnectCode.NOT_FOUND))))
        assertEquals(MusicMode.NOT_CONFIGURED, modeOf(state(null, RemoteFailure.NotConfigured)))
        assertEquals(MusicMode.OFFLINE, modeOf(state(null, notFound.copy(httpStatus = 502))))
    }

    @Test
    fun bulbFollowsPlaybackVolumeAndCurrentArtwork() {
        val pixels = ArtworkPixels("a1", 1, intArrayOf(0))
        val look = ArtworkLook(Artwork("a1", byteArrayOf(1)), pixels)
        val playing = musicUiState(state(MusicFakes.playing), look, UserDrag(), PlayerSheet.EXPANDED, 0)
        assertEquals(BulbScene(true, 0.35f, "Midnight City|M83|Hurry Up, We're Dreaming", pixels), playing.bulb)
        assertEquals(PlayerSheet.EXPANDED, playing.sheet)
        val paused = musicUiState(state(MusicFakes.playing.copy(status = PlaybackStatus.PAUSED)), look, UserDrag(volume = 100), PlayerSheet.COLLAPSED, 0)
        assertEquals(false, paused.bulb.playing)
        assertEquals(1f, paused.bulb.loudness, 0f)
        val stale = musicUiState(state(MusicFakes.playing), look.copy(artwork = Artwork("old", byteArrayOf(1))), UserDrag(), PlayerSheet.COLLAPSED, 0)
        assertNull(stale.bulb.artwork)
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
