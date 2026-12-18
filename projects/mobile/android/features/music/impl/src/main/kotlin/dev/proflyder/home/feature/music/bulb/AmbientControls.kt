package dev.proflyder.home.feature.music.bulb

import android.graphics.Color
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin

internal class AmbientControls(private val scene: BulbScene) {
    private val seed = abs(scene.trackKey.hashCode())
    private val phase = (seed % PHASE_STEPS).toFloat() / PHASE_STEPS * TAU
    private val section = SECTION_FLOOR + (seed % SECTIONS).toFloat() / (SECTIONS - 1) * (1f - SECTION_FLOOR)
    private val tone = TONE_FLOOR + (seed / SECTIONS % PHASE_STEPS).toFloat() / PHASE_STEPS * TONE_SPAN
    private val brightness = scene.palette?.let(::lightnessOf) ?: DEFAULT_BRIGHTNESS
    private val energy = if (scene.playing) ENERGY_FLOOR + ENERGY_SPAN * scene.loudness else REST_ENERGY
    private var announced = false

    fun at(tick: Long, output: FloatArray) {
        val seconds = tick.toFloat() / TICKS_PER_SECOND
        output[LOW] = band(seconds, LOW_PERIOD)
        output[BODY] = band(seconds, BODY_PERIOD)
        output[AIR] = band(seconds, AIR_PERIOD)
        output[ENERGY] = energy
        output[TONE] = tone
        output[BRIGHTNESS] = brightness
        output[FLUX] = (abs(slope(seconds, BODY_PERIOD)) * energy).coerceIn(0f, 1f)
        output[IMPACT] = 0f
        output[ACCENT] = 0f
        output[SECTION] = if (announced) 0f else section
        announced = true
    }

    private fun band(seconds: Float, period: Float): Float =
        (energy * (BAND_BASE + BAND_SWING * sin(TAU * seconds / period + phase))).coerceIn(0f, 1f)

    private fun slope(seconds: Float, period: Float): Float = cos(TAU * seconds / period + phase)

    private fun lightnessOf(palette: BulbPalette): Float =
        palette.colors.map { rgb -> (Color.red(rgb) + Color.green(rgb) + Color.blue(rgb)) / RGB_SUM }.average().toFloat()

    companion object {
        const val SIZE = 10
        const val FIRST_EVENT = 7
        const val TICKS_PER_SECOND = 100
        private const val LOW = 0
        private const val BODY = 1
        private const val AIR = 2
        private const val ENERGY = 3
        private const val TONE = 4
        private const val BRIGHTNESS = 5
        private const val FLUX = 6
        private const val IMPACT = 7
        private const val ACCENT = 8
        private const val SECTION = 9
        private const val TAU = (2 * PI).toFloat()
        private const val PHASE_STEPS = 360
        private const val SECTIONS = 4
        private const val SECTION_FLOOR = 0.2f
        private const val TONE_FLOOR = 0.3f
        private const val TONE_SPAN = 0.4f
        private const val DEFAULT_BRIGHTNESS = 0.5f
        private const val ENERGY_FLOOR = 0.25f
        private const val ENERGY_SPAN = 0.45f
        private const val REST_ENERGY = 0.04f
        private const val BAND_BASE = 0.6f
        private const val BAND_SWING = 0.4f
        private const val LOW_PERIOD = 7.3f
        private const val BODY_PERIOD = 4.1f
        private const val AIR_PERIOD = 2.9f
        private const val RGB_SUM = 765f
    }
}
