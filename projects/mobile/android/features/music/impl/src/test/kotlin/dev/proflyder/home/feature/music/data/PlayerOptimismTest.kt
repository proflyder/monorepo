package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.feature.music.MusicFakes
import org.junit.Assert.assertEquals
import org.junit.Test

class PlayerOptimismTest {
    private val player = MusicFakes.playing

    @Test
    fun playPauseFreezesThePositionWhenPausing() {
        val paused = player.expecting(PlayerCommand.PlayPause, positionNow = 70_000)
        assertEquals(PlaybackStatus.PAUSED, paused.status)
        assertEquals(70_000L, paused.positionMs)
        assertEquals(PlaybackStatus.PLAYING, paused.expecting(PlayerCommand.PlayPause, 70_000).status)
    }

    @Test
    fun seekAndVolumeAreClamped() {
        assertEquals(243_000L, player.expecting(PlayerCommand.Seek(999_999), 0).positionMs)
        assertEquals(0L, player.expecting(PlayerCommand.Seek(-5), 0).positionMs)
        assertEquals(100, player.expecting(PlayerCommand.Volume(150), 0).volume)
    }

    @Test
    fun trackChangesRestartThePosition() {
        assertEquals(0L, player.expecting(PlayerCommand.Next, 90_000).positionMs)
    }
}
