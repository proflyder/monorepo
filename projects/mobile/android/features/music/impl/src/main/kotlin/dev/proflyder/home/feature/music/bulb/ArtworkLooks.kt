package dev.proflyder.home.feature.music.bulb

import android.graphics.Bitmap
import androidx.core.graphics.scale
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.presentation.decodeArtwork
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

internal data class ArtworkLook(
    val artwork: Artwork? = null,
    val pixels: ArtworkPixels? = null,
)

internal interface ArtworkLooks {
    suspend fun lookOf(artwork: Artwork?): ArtworkLook
}

internal class SampledArtworkLooks(
    private val dispatcher: CoroutineDispatcher,
) : ArtworkLooks {
    override suspend fun lookOf(artwork: Artwork?): ArtworkLook {
        artwork ?: return ArtworkLook()
        val pixels = withContext(dispatcher) { decodeArtwork(artwork)?.let { sample(artwork.version, it) } }
        return ArtworkLook(artwork, pixels)
    }

    private fun sample(version: String, bitmap: Bitmap): ArtworkPixels {
        val scaled = bitmap.scale(SIDE, SIDE)
        val argb = IntArray(SIDE * SIDE).also { scaled.getPixels(it, 0, SIDE, 0, 0, SIDE, SIDE) }
        if (scaled !== bitmap) scaled.recycle()
        return ArtworkPixels(version, SIDE, argb)
    }

    companion object {
        const val SIDE = 48
    }
}
