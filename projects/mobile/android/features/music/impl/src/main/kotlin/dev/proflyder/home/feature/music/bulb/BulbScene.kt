package dev.proflyder.home.feature.music.bulb

import androidx.annotation.ColorInt

internal data class BulbScene(
    val playing: Boolean = false,
    val loudness: Float = 0f,
    val trackKey: String = "",
    val palette: BulbPalette? = null,
)

internal data class BulbPalette(@ColorInt val colors: List<Int>) {
    init {
        require(colors.size == SIZE)
    }

    companion object {
        const val SIZE = 4
    }
}

private const val PALETTE_BASE = 48
private const val PALETTE_STRIDE = 4
private const val CHANNEL_MAX = 255f

internal fun BulbPalette.writeInto(snapshot: FloatArray) {
    colors.forEachIndexed { index, rgb -> snapshot.writeColor(PALETTE_BASE + index * PALETTE_STRIDE, rgb) }
}

private fun FloatArray.writeColor(slot: Int, rgb: Int) {
    this[slot] = android.graphics.Color.red(rgb) / CHANNEL_MAX
    this[slot + 1] = android.graphics.Color.green(rgb) / CHANNEL_MAX
    this[slot + 2] = android.graphics.Color.blue(rgb) / CHANNEL_MAX
}
