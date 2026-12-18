package dev.proflyder.home.feature.music

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StationPlayer
import kotlinx.coroutines.flow.StateFlow

data class PlayerState(
    val loading: Boolean = true,
    val player: StationPlayer? = null,
    val failure: RemoteFailure? = null,
    val anchoredAtNanos: Long = 0,
) {
    val active: Boolean get() = failure == null && player?.active == true

    fun positionAt(nowNanos: Long): Long =
        player?.positionAfter((nowNanos - anchoredAtNanos) / NANOS_PER_MILLI) ?: 0

    private companion object {
        const val NANOS_PER_MILLI = 1_000_000L
    }
}

data class Artwork(val version: String, val bytes: ByteArray) {
    override fun equals(other: Any?): Boolean = other is Artwork && other.version == version

    override fun hashCode(): Int = version.hashCode()
}

interface MusicPlayer {
    val state: StateFlow<PlayerState>

    val artwork: StateFlow<Artwork?>

    fun refresh()

    suspend fun send(command: PlayerCommand): Outcome<Unit>
}
