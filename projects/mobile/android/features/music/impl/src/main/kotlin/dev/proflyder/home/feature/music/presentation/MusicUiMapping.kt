package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.bulb.ArtworkLook
import dev.proflyder.home.feature.music.bulb.BulbScene

internal data class UserDrag(
    val seekMs: Long? = null,
    val volume: Int? = null,
)

internal fun musicUiState(
    state: PlayerState,
    look: ArtworkLook,
    drag: UserDrag,
    sheet: PlayerSheet,
    nowNanos: Long,
): MusicUiState {
    val player = state.player
    val mode = modeOf(state)
    if (player == null || mode != MusicMode.PLAYING) return MusicUiState(mode = mode, failure = state.failure)
    val current = look.takeIf { it.artwork?.version == player.artwork } ?: ArtworkLook()
    val volume = drag.volume ?: player.volume
    return MusicUiState(
        mode = mode,
        track = TrackUi(player.title, player.artist, player.album),
        artwork = current.artwork,
        transport = transportOf(player),
        progress = ProgressUi(
            positionMs = drag.seekMs ?: state.positionAt(nowNanos),
            durationMs = player.durationMs,
            seekable = PlayerAction.SEEK in player.actions && player.durationMs > 0,
        ),
        volume = VolumeUi(level = volume, enabled = PlayerAction.VOLUME in player.actions),
        sheet = sheet,
        bulb = BulbScene(
            playing = player.status == PlaybackStatus.PLAYING,
            loudness = (volume.toFloat() / MAX_VOLUME).coerceIn(0f, 1f),
            trackKey = listOf(player.title, player.artist, player.album).joinToString(TRACK_KEY_SEPARATOR),
            palette = current.palette,
        ),
    )
}

internal fun musicUiState(state: PlayerState, artwork: Artwork?, drag: UserDrag, nowNanos: Long): MusicUiState =
    musicUiState(state, ArtworkLook(artwork), drag, PlayerSheet.COLLAPSED, nowNanos)

internal fun modeOf(state: PlayerState): MusicMode {
    val player = state.player
    val failure = state.failure
    return when {
        failure != null && failure.meansNotConfigured() -> MusicMode.NOT_CONFIGURED
        failure != null -> MusicMode.OFFLINE
        player == null -> MusicMode.LOADING
        !player.configured -> MusicMode.NOT_CONFIGURED
        player.status == PlaybackStatus.UNAVAILABLE -> MusicMode.STATION_UNAVAILABLE
        player.active -> MusicMode.PLAYING
        else -> MusicMode.IDLE
    }
}

internal fun RemoteFailure.meansNotConfigured(): Boolean = when (this) {
    RemoteFailure.NotConfigured -> true
    is RemoteFailure.Server -> httpStatus == HTTP_NOT_FOUND || code == ConnectCode.NOT_FOUND
    else -> false
}

private fun transportOf(player: StationPlayer): TransportUi = TransportUi(
    playing = player.status == PlaybackStatus.PLAYING,
    canPlayPause = PlayerAction.PLAY_PAUSE in player.actions,
    canNext = PlayerAction.NEXT in player.actions,
    canPrevious = PlayerAction.PREVIOUS in player.actions,
)

private const val MAX_VOLUME = 100
private const val HTTP_NOT_FOUND = 404
private const val TRACK_KEY_SEPARATOR = "|"
