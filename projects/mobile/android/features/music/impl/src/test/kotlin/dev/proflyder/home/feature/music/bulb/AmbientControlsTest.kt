package dev.proflyder.home.feature.music.bulb

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AmbientControlsTest {
    private val playing = BulbScene(playing = true, loudness = 0.8f, trackKey = "Midnight City|M83|Hurry Up")

    @Test
    fun everyControlStaysInTheUnitRangeForAMinute() {
        val output = FloatArray(AmbientControls.SIZE)
        val controls = AmbientControls(playing)
        (0L until MINUTE_TICKS).forEach { tick ->
            controls.at(tick, output)
            assertTrue(output.joinToString(), output.all { it in 0f..1f })
        }
    }

    @Test
    fun withoutPcmThereAreNoBeats() {
        val output = FloatArray(AmbientControls.SIZE)
        AmbientControls(playing).at(TICK, output)
        assertEquals(0f, output[IMPACT], 0f)
        assertEquals(0f, output[ACCENT], 0f)
    }

    @Test
    fun aTrackChangeIsAnnouncedOnceAsASection() {
        val output = FloatArray(AmbientControls.SIZE)
        val controls = AmbientControls(playing)
        controls.at(1, output)
        assertTrue(output[SECTION] > 0f)
        controls.at(2, output)
        assertEquals(0f, output[SECTION], 0f)
    }

    @Test
    fun pauseCalmsTheEnergyAndLoudnessRaisesIt() {
        assertTrue(energy(playing.copy(playing = false)) < energy(playing.copy(loudness = 0.1f)))
        assertTrue(energy(playing.copy(loudness = 0.1f)) < energy(playing))
    }

    @Test
    fun theSameTrackGivesTheSameMotion() {
        val first = FloatArray(AmbientControls.SIZE).also { AmbientControls(playing).at(TICK, it) }
        val second = FloatArray(AmbientControls.SIZE).also { AmbientControls(playing.copy()).at(TICK, it) }
        assertArrayEquals(first, second, 0f)
    }

    private fun energy(scene: BulbScene): Float = FloatArray(AmbientControls.SIZE).also { AmbientControls(scene).at(TICK, it) }[ENERGY]

    private companion object {
        const val MINUTE_TICKS = 6_000L
        const val TICK = 1_234L
        const val ENERGY = 3
        const val IMPACT = 7
        const val ACCENT = 8
        const val SECTION = 9
    }
}
