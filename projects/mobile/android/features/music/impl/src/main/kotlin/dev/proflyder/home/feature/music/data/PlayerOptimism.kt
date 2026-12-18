package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer

internal fun StationPlayer.expecting(command: PlayerCommand, positionNow: Long): StationPlayer = when (command) {
    PlayerCommand.PlayPause -> toggled(positionNow)
    PlayerCommand.Play -> copy(status = PlaybackStatus.PLAYING, positionMs = positionNow)
    PlayerCommand.Pause -> copy(status = PlaybackStatus.PAUSED, positionMs = positionNow)
    PlayerCommand.Next, PlayerCommand.Previous -> copy(positionMs = 0)
    is PlayerCommand.Seek -> copy(positionMs = command.positionMs.coerceIn(0, durationMs.takeIf { it > 0 } ?: Long.MAX_VALUE))
    is PlayerCommand.Volume -> copy(volume = command.level.coerceIn(0, MAX_VOLUME))
    is PlayerCommand.Mute -> copy(muted = command.muted)
}

private fun StationPlayer.toggled(positionNow: Long): StationPlayer = when (status) {
    PlaybackStatus.PLAYING -> copy(status = PlaybackStatus.PAUSED, positionMs = positionNow)
    else -> copy(status = PlaybackStatus.PLAYING, positionMs = positionNow)
}

internal const val MAX_VOLUME = 100
