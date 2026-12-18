package dev.proflyder.home.feature.music.bulb

import android.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BulbTimelineTest {
    private val motion = RecordingMotion()
    private val timeline = BulbTimeline(motion)
    private val scene = BulbScene(playing = true, loudness = 0.5f, trackKey = "song")

    @Test
    fun controlsArriveEveryTenMillisecondsAndTheLatestTickIsSampled() {
        assertNull(timeline.advance(scene, START, ASPECT))
        timeline.advance(scene, START + 105 * MILLI, ASPECT)
        assertEquals(10, motion.controls)
        assertEquals(100_000L, motion.sampledUs)
    }

    @Test
    fun aLongPauseFeedsAtMostTheHistoryWindow() {
        timeline.advance(scene, START, ASPECT)
        timeline.advance(scene, START + 60 * SECOND, ASPECT)
        assertEquals(BulbTimeline.HISTORY.toInt(), motion.controls)
        timeline.advance(scene, START + 60 * SECOND + 20 * MILLI, ASPECT)
        assertEquals(BulbTimeline.HISTORY.toInt() + 2, motion.controls)
    }

    @Test
    fun artworkColorsReplaceThePaletteSlots() {
        val palette = BulbPalette(listOf(Color.RED, Color.GREEN, Color.BLUE, Color.WHITE))
        timeline.advance(scene.copy(palette = palette), START, ASPECT)
        val snapshot = checkNotNull(timeline.advance(scene.copy(palette = palette), START + 20 * MILLI, ASPECT))
        assertEquals(listOf(1f, 0f, 0f), snapshot.slice(48..50))
        assertEquals(listOf(0f, 1f, 0f), snapshot.slice(52..54))
        assertEquals(listOf(0f, 0f, 1f), snapshot.slice(56..58))
        assertEquals(listOf(1f, 1f, 1f), snapshot.slice(60..62))
    }

    @Test
    fun stationFramesDriveTheSceneAndAnUnderrunHoldsWithoutBeats() {
        val frames = ArrayDeque(listOf(0.9f, 0.4f))
        val live = LiveControls { output -> frames.removeFirstOrNull()?.let { output.fill(it); true } ?: false }
        val recording = RecordingMotion()
        val driven = BulbTimeline(recording, live)
        driven.advance(scene, START, ASPECT)
        driven.advance(scene, START + 30 * MILLI, ASPECT)
        assertEquals(0.9f, recording.history[0][IMPACT], 0f)
        assertEquals(0.4f, recording.history[1][ENERGY], 0f)
        assertEquals(0.4f, recording.history[2][ENERGY], 0f)
        assertEquals(0f, recording.history[2][IMPACT], 0f)
        assertEquals(2L, driven.liveTicks)
    }

    @Test
    fun withoutStationFramesTheAmbientMotionTakesOverAfterTheHold() {
        val recording = RecordingMotion()
        val driven = BulbTimeline(recording, LiveControls { false })
        driven.advance(scene, START, ASPECT)
        driven.advance(scene, START + 20 * MILLI, ASPECT)
        val expected = FloatArray(AmbientControls.SIZE).also { AmbientControls(scene).at(1, it) }
        assertEquals(expected.toList(), recording.history[0].toList())
    }

    private class RecordingMotion : MotionPort {
        var controls = 0
        var sampledUs = -1L
        val history = mutableListOf<FloatArray>()

        override fun controls(values: FloatArray) {
            check(values.size == AmbientControls.SIZE && values.all { it in 0f..1f })
            history += values.copyOf()
            controls += 1
        }

        override fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean {
            check(timeUs <= controls * 10_000L)
            sampledUs = timeUs
            return true
        }
    }

    private companion object {
        const val START = 5_000_000_000L
        const val MILLI = 1_000_000L
        const val SECOND = 1_000_000_000L
        const val ASPECT = 1f
        const val ENERGY = 3
        const val IMPACT = 7
    }
}
