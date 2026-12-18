package dev.proflyder.home.feature.music.media

import android.media.VolumeProvider
import dev.proflyder.home.core.model.PlayerCommand

internal class StationVolume(private val send: (PlayerCommand) -> Unit) :
    VolumeProvider(VOLUME_CONTROL_ABSOLUTE, MAX_LEVEL, 0) {
    override fun onSetVolumeTo(volume: Int) = change(volume)

    override fun onAdjustVolume(direction: Int) = change(currentVolume + direction * STEP)

    private fun change(level: Int) {
        val next = level.coerceIn(0, MAX_LEVEL)
        currentVolume = next
        send(PlayerCommand.Volume(next))
    }

    private companion object {
        const val MAX_LEVEL = 100
        const val STEP = 5
    }
}
