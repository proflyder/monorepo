package dev.proflyder.home.feature.music.media

import android.graphics.Bitmap
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.PlayerState

internal data class MediaSnapshot(val state: PlayerState, val artwork: Bitmap?) {
    val visiblePlayer: StationPlayer? get() = state.player?.takeIf { state.active }
}
