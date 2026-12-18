package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.bulb.BulbScene

internal enum class MusicMode {
    LOADING,
    NOT_CONFIGURED,
    OFFLINE,
    STATION_UNAVAILABLE,
    IDLE,
    PLAYING,
}

internal data class TrackUi(
    val title: String = "",
    val artist: String = "",
    val album: String = "",
)

internal data class TransportUi(
    val playing: Boolean = false,
    val canPlayPause: Boolean = false,
    val canNext: Boolean = false,
    val canPrevious: Boolean = false,
)

internal data class ProgressUi(
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val seekable: Boolean = false,
)

internal data class VolumeUi(
    val level: Int = 0,
    val enabled: Boolean = false,
)

internal enum class PlayerSheet {
    COLLAPSED,
    EXPANDED,
}

internal data class MusicUiState(
    val mode: MusicMode = MusicMode.LOADING,
    val failure: RemoteFailure? = null,
    val track: TrackUi = TrackUi(),
    val artwork: Artwork? = null,
    val transport: TransportUi = TransportUi(),
    val progress: ProgressUi = ProgressUi(),
    val volume: VolumeUi = VolumeUi(),
    val sheet: PlayerSheet = PlayerSheet.COLLAPSED,
    val bulb: BulbScene = BulbScene(),
)

internal sealed interface MusicIntent {
    data object PlayPause : MusicIntent
    data object Next : MusicIntent
    data object Previous : MusicIntent
    data object Retry : MusicIntent
    data object Expand : MusicIntent
    data object Collapse : MusicIntent
    data class HeroShown(val shown: Boolean) : MusicIntent
    data object SeekStarted : MusicIntent
    data class SeekMoved(val positionMs: Long) : MusicIntent
    data class SeekFinished(val positionMs: Long) : MusicIntent
    data object VolumeStarted : MusicIntent
    data class VolumeMoved(val level: Int) : MusicIntent
    data class VolumeFinished(val level: Int) : MusicIntent
}

internal sealed interface MusicEvent {
    data class CommandFailed(val failure: RemoteFailure) : MusicEvent
}
