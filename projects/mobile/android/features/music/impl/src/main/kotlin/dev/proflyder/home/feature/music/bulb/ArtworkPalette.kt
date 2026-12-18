package dev.proflyder.home.feature.music.bulb

import android.graphics.Bitmap
import androidx.palette.graphics.Palette
import androidx.palette.graphics.Target

internal fun interface ArtworkPalette {
    fun extract(bitmap: Bitmap): BulbPalette?
}

internal object SwatchArtworkPalette : ArtworkPalette {
    private val targets = listOf(Target.VIBRANT, Target.LIGHT_VIBRANT, Target.DARK_VIBRANT, Target.MUTED)
    private const val MAX_AREA = 64 * 64

    override fun extract(bitmap: Bitmap): BulbPalette? {
        val palette = Palette.from(bitmap).resizeBitmapArea(MAX_AREA).generate()
        val fallback = palette.dominantSwatch?.rgb ?: return null
        return BulbPalette(targets.map { target -> palette.getSwatchForTarget(target)?.rgb ?: fallback })
    }
}
