package dev.proflyder.home.core.model

enum class PlaybackStatus {
    PLAYING,
    PAUSED,
    IDLE,
    OFF,
    UNAVAILABLE,
}

enum class PlayerAction {
    PLAY_PAUSE,
    NEXT,
    PREVIOUS,
    SEEK,
    VOLUME,
    MUTE,
}

data class StationPlayer(
    val configured: Boolean = false,
    val status: PlaybackStatus = PlaybackStatus.UNAVAILABLE,
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val source: String = "",
    val artwork: String = "",
    val durationMs: Long = 0,
    val positionMs: Long = 0,
    val volume: Int = 0,
    val muted: Boolean = false,
    val actions: Set<PlayerAction> = emptySet(),
) {
    val hasMedia: Boolean get() = title.isNotEmpty() && status != PlaybackStatus.UNAVAILABLE

    val active: Boolean get() = hasMedia && (status == PlaybackStatus.PLAYING || status == PlaybackStatus.PAUSED)

    fun positionAfter(elapsedMs: Long): Long {
        val moved = if (status == PlaybackStatus.PLAYING) positionMs + elapsedMs.coerceAtLeast(0) else positionMs
        return if (durationMs > 0) moved.coerceAtMost(durationMs) else moved
    }
}

sealed interface PlayerCommand {
    data object PlayPause : PlayerCommand
    data object Play : PlayerCommand
    data object Pause : PlayerCommand
    data object Next : PlayerCommand
    data object Previous : PlayerCommand
    data class Seek(val positionMs: Long) : PlayerCommand
    data class Volume(val level: Int) : PlayerCommand
    data class Mute(val muted: Boolean) : PlayerCommand
}
