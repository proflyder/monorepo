package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.PlayerState

internal data class UserDrag(
    val seekMs: Long? = null,
    val volume: Int? = null,
)

internal fun musicUiState(state: PlayerState, artwork: Artwork?, drag: UserDrag, nowNanos: Long): MusicUiState {
    val player = state.player
    val mode = modeOf(state)
    if (player == null || mode != MusicMode.PLAYING) return MusicUiState(mode = mode, failure = state.failure)
    return MusicUiState(
        mode = mode,
        track = TrackUi(player.title, player.artist, player.album),
        artwork = artwork?.takeIf { it.version == player.artwork },
        transport = transportOf(player),
        progress = ProgressUi(
            positionMs = drag.seekMs ?: state.positionAt(nowNanos),
            durationMs = player.durationMs,
            seekable = PlayerAction.SEEK in player.actions && player.durationMs > 0,
        ),
        volume = VolumeUi(level = drag.volume ?: player.volume, enabled = PlayerAction.VOLUME in player.actions),
    )
}

internal fun modeOf(state: PlayerState): MusicMode {
    val player = state.player
    return when {
        state.failure != null -> MusicMode.OFFLINE
        player == null -> MusicMode.LOADING
        !player.configured -> MusicMode.NOT_CONFIGURED
        player.status == PlaybackStatus.UNAVAILABLE -> MusicMode.STATION_UNAVAILABLE
        player.active -> MusicMode.PLAYING
        else -> MusicMode.IDLE
    }
}

private fun transportOf(player: StationPlayer): TransportUi = TransportUi(
    playing = player.status == PlaybackStatus.PLAYING,
    canPlayPause = PlayerAction.PLAY_PAUSE in player.actions,
    canNext = PlayerAction.NEXT in player.actions,
    canPrevious = PlayerAction.PREVIOUS in player.actions,
)
