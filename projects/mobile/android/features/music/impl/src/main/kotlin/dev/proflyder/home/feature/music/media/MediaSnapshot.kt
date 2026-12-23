package dev.proflyder.home.feature.music.media

import android.graphics.Bitmap
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.PlayerState
import kotlin.math.absoluteValue

internal data class MediaSnapshot(val state: PlayerState, val artwork: Bitmap?) {
    val visiblePlayer: StationPlayer? get() = state.player?.takeIf { state.active }

    fun covers(next: MediaSnapshot): Boolean =
        artwork === next.artwork && state.withoutPosition() == next.state.withoutPosition() && keepsTimeWith(next.state)

    private fun keepsTimeWith(next: PlayerState): Boolean {
        val drift = next.positionAt(next.anchoredAtNanos) - state.positionAt(next.anchoredAtNanos)
        val age = next.anchoredAtNanos - state.anchoredAtNanos
        return drift.absoluteValue <= DRIFT_MS && age < REPUBLISH_NANOS
    }

    private fun PlayerState.withoutPosition(): PlayerState = copy(player = player?.copy(positionMs = 0), anchoredAtNanos = 0)

    internal companion object {
        const val DRIFT_MS = 1_000L
        const val REPUBLISH_NANOS = PlayerNotification.STALE_AFTER_MS / 2 * 1_000_000
    }
}
