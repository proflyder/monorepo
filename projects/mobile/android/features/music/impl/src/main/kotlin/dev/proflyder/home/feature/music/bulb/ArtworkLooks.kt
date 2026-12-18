package dev.proflyder.home.feature.music.bulb

import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.presentation.decodeArtwork
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

internal data class ArtworkLook(
    val artwork: Artwork? = null,
    val palette: BulbPalette? = null,
)

internal interface ArtworkLooks {
    suspend fun lookOf(artwork: Artwork?): ArtworkLook
}

internal class PaletteArtworkLooks(
    private val dispatcher: CoroutineDispatcher,
) : ArtworkLooks {
    override suspend fun lookOf(artwork: Artwork?): ArtworkLook {
        artwork ?: return ArtworkLook()
        val palette = withContext(dispatcher) { decodeArtwork(artwork)?.let(SwatchArtworkPalette::extract) }
        return ArtworkLook(artwork, palette)
    }
}
