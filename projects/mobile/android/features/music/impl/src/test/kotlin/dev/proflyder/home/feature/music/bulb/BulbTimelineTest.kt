package dev.proflyder.home.feature.music.bulb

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
        assertEquals(10, motion.ticks)
        assertEquals(100_000L, motion.sampledUs)
    }

    @Test
    fun aLongPauseFeedsAtMostTheHistoryWindow() {
        timeline.advance(scene, START, ASPECT)
        timeline.advance(scene, START + 60 * SECOND, ASPECT)
        assertEquals(BulbTimeline.HISTORY.toInt(), motion.ticks)
        timeline.advance(scene, START + 60 * SECOND + 20 * MILLI, ASPECT)
        assertEquals(BulbTimeline.HISTORY.toInt() + 2, motion.ticks)
    }

    @Test
    fun theLookIsSetOnceAndTrackChangesReachTheCore() {
        timeline.advance(scene, START, ASPECT)
        timeline.advance(scene, START + 20 * MILLI, ASPECT)
        timeline.advance(scene.copy(loudness = 0.8f), START + 30 * MILLI, ASPECT)
        assertEquals(listOf("look 1.0 1.0 1.0 0.45 1.0 1.0", "track song true 0.5", "gap", "gap", "track song true 0.8", "gap"), motion.log)
    }

    @Test
    fun artworkIsSentOncePerVersion() {
        val pixels = ArtworkPixels("a1", 1, intArrayOf(0))
        timeline.advance(scene.copy(artwork = pixels), START, ASPECT)
        timeline.advance(scene.copy(artwork = ArtworkPixels("a1", 1, intArrayOf(1))), START + 10 * MILLI, ASPECT)
        timeline.advance(scene.copy(artwork = ArtworkPixels("a2", 1, intArrayOf(1))), START + 20 * MILLI, ASPECT)
        assertEquals(listOf("artwork a1", "artwork a2"), motion.log.filter { it.startsWith("artwork") })
    }

    @Test
    fun stationFixtureReachesTheCoreAsTheSameLiveAndGapSequence() {
        val lines = checkNotNull(javaClass.getResourceAsStream("/fixtures/bulb-timeline.txt")).bufferedReader().readLines()
        val ops = lines.drop(1).filter(String::isNotBlank)
        val frames = ArrayDeque(ops.map { line -> line.takeIf { it.startsWith("f ") }?.split(" ")?.drop(1)?.map(String::toFloat) })
        val live = LiveControls { output -> frames.removeFirstOrNull()?.also { it.toFloatArray().copyInto(output) } != null }
        val recording = RecordingMotion()
        val driven = BulbTimeline(recording, live)
        (0..ops.size).forEach { tick -> driven.advance(scene, START + tick * 10 * MILLI, ASPECT) }
        val expected = ops.map { line -> if (line == "g") "gap" else line.replaceFirst("f ", "controls ") }
        assertEquals(expected, recording.log.drop(2).map(::normalize))
        assertEquals(ops.count { it.startsWith("f ") }.toLong(), driven.liveTicks)
    }

    private fun normalize(entry: String): String =
        entry.split(" ").joinToString(" ") { part -> part.toFloatOrNull()?.let(::trim) ?: part }

    private fun trim(value: Float): String = value.toBigDecimal().stripTrailingZeros().toPlainString().let { if (it == "0") "0" else it }

    private class RecordingMotion : MotionPort {
        var ticks = 0
        var sampledUs = -1L
        val log = mutableListOf<String>()

        override fun controls(values: FloatArray) {
            check(values.size == BulbTimeline.CONTROLS && values.all { it in 0f..1f })
            log += "controls " + values.joinToString(" ")
            ticks += 1
        }

        override fun gap() {
            log += "gap"
            ticks += 1
        }

        override fun look(values: FloatArray) {
            log += "look " + values.joinToString(" ")
        }

        override fun track(key: String, playing: Boolean, loudness: Float) {
            log += "track $key $playing $loudness"
        }

        override fun artwork(pixels: ArtworkPixels): Boolean {
            log += "artwork ${pixels.version}"
            return true
        }

        override fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean {
            check(timeUs <= ticks * 10_000L)
            sampledUs = timeUs
            return true
        }
    }

    private companion object {
        const val START = 5_000_000_000L
        const val MILLI = 1_000_000L
        const val SECOND = 1_000_000_000L
        const val ASPECT = 1f
    }
}
