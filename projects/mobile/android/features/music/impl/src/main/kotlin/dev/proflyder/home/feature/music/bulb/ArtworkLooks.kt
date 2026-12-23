package dev.proflyder.home.feature.music.bulb

import android.graphics.Bitmap
import androidx.core.graphics.scale
import dev.proflyder.home.feature.music.data.Cover
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

internal data class ArtworkLook(
    val cover: Cover? = null,
    val pixels: ArtworkPixels? = null,
)

internal interface ArtworkLooks {
    suspend fun lookOf(cover: Cover?): ArtworkLook
}

internal class SampledArtworkLooks(
    private val dispatcher: CoroutineDispatcher,
) : ArtworkLooks {
    override suspend fun lookOf(cover: Cover?): ArtworkLook {
        cover ?: return ArtworkLook()
        return ArtworkLook(cover, withContext(dispatcher) { sample(cover.version, cover.image) })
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
