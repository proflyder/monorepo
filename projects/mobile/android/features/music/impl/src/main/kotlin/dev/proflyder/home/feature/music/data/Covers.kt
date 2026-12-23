package dev.proflyder.home.feature.music.data

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicPlayer
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn

internal data class Cover(val version: String, val image: Bitmap)

internal interface Covers {
    val current: StateFlow<Cover?>
}

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
internal class DecodedCovers(
    player: MusicPlayer,
    scope: CoroutineScope,
    @IoDispatcher dispatcher: CoroutineDispatcher,
) : Covers {
    override val current: StateFlow<Cover?> = player.artwork
        .map { it?.let(::decode) }
        .flowOn(dispatcher)
        .stateIn(scope, SharingStarted.Eagerly, null)

    private fun decode(artwork: Artwork): Cover? =
        BitmapFactory.decodeByteArray(artwork.bytes, 0, artwork.bytes.size)?.let { Cover(artwork.version, it) }
}
