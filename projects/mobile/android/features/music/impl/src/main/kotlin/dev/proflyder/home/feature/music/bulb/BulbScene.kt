package dev.proflyder.home.feature.music.bulb

import androidx.annotation.ColorInt
import kotlin.math.cos
import kotlin.math.sin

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

private const val HUE_SLOT = 15
private const val TINTED_COLORS = 3
private const val GREY_AXIS = 0.57735026f
private const val THIRD = 3f

internal fun BulbPalette.writeInto(snapshot: FloatArray) {
    colors.forEachIndexed { index, rgb -> snapshot.writeColor(PALETTE_BASE + index * PALETTE_STRIDE, rgb) }
}

internal fun BulbPalette.writeTinted(snapshot: FloatArray) {
    writeInto(snapshot)
    val angle = snapshot[HUE_SLOT]
    val c = cos(angle)
    val k = sin(angle) * GREY_AXIS
    repeat(TINTED_COLORS) { snapshot.rotateColor(PALETTE_BASE + it * PALETTE_STRIDE, c, k) }
}

private fun FloatArray.rotateColor(slot: Int, c: Float, k: Float) {
    val r = this[slot]
    val g = this[slot + 1]
    val b = this[slot + 2]
    val m = (r + g + b) * (1f - c) / THIRD
    this[slot] = (c * r + m + k * (b - g)).coerceIn(0f, 1f)
    this[slot + 1] = (c * g + m + k * (r - b)).coerceIn(0f, 1f)
    this[slot + 2] = (c * b + m + k * (g - r)).coerceIn(0f, 1f)
}

private fun FloatArray.writeColor(slot: Int, rgb: Int) {
    this[slot] = android.graphics.Color.red(rgb) / CHANNEL_MAX
    this[slot + 1] = android.graphics.Color.green(rgb) / CHANNEL_MAX
    this[slot + 2] = android.graphics.Color.blue(rgb) / CHANNEL_MAX
}
