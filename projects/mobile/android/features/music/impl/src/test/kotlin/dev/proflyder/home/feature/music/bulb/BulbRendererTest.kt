package dev.proflyder.home.feature.music.bulb

import android.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import kotlin.concurrent.thread

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BulbRendererTest {
    private val motions = mutableListOf<CountingMotion>()
    private val layers = mutableListOf<CountingLayer>()
    private val spills = mutableListOf<CountingLayer>()
    private val renderer = BulbRenderer(
        assets = RuntimeEnvironment.getApplication().assets,
        background = Color.BLACK,
        bulbSide = BULB_SIDE,
        live = LiveControls { false },
        motions = { CountingMotion().also(motions::add) },
        layers = { CountingLayer().also(layers::add) },
        spills = { CountingLayer().also(spills::add) },
        spillPort = SpillPort { _, _, _ -> },
    )

    @Test
    fun aNewGlThreadGetsItsOwnMotionAndReleaseClosesNativeObjects() {
        onGlThread { renderer.onSurfaceCreated(null, null) }
        assertEquals(1, motions.size)
        onGlThread { renderer.onSurfaceCreated(null, null) }
        assertEquals(2, motions.size)
        assertEquals(listOf(true, false), layers.map { it.closed })
        onGlThread { renderer.release() }
        assertEquals(false, motions[1].closed)
        assertEquals(listOf(true, true), layers.map { it.closed })
        assertEquals(listOf(true, true), spills.map { it.closed })
    }

    @Test
    fun reflectionsOffSkipsTheSpillLayer() {
        val plain = BulbRenderer(
            assets = RuntimeEnvironment.getApplication().assets,
            background = Color.BLACK,
            bulbSide = BULB_SIDE,
            live = LiveControls { false },
            look = BulbLook(reflections = false),
            motions = { CountingMotion() },
            layers = { CountingLayer() },
            spills = { CountingLayer().also(spills::add) },
        )
        onGlThread { plain.onSurfaceCreated(null, null) }
        assertEquals(0, spills.size)
    }

    @Test
    fun releaseOnTheOwnerThreadClosesTheMotion() {
        onGlThread {
            renderer.onSurfaceCreated(null, null)
            renderer.onSurfaceCreated(null, null)
            renderer.release()
        }
        assertEquals(1, motions.size)
        assertEquals(true, motions.single().closed)
        assertEquals(listOf(true, true), layers.map { it.closed })
    }

    @Test
    fun spillSpansTheWholeSurfaceWhileTheBulbKeepsItsSide() {
        renderer.onSurfaceChanged(null, SCREEN_WIDTH, SCREEN_HEIGHT)
        val place = renderer.spillPlace()
        assertEquals(0f, place[0], 0f)
        assertEquals(0f, place[1], 0f)
        assertEquals(0.68f * BULB_SIDE / SCREEN_HEIGHT, place[2], 1e-6f)
        assertEquals(SCREEN_WIDTH.toFloat() / SCREEN_HEIGHT, place[3], 1e-6f)
    }

    @Test
    fun aSurfaceNarrowerThanTheBulbShrinksIt() {
        renderer.onSurfaceChanged(null, NARROW, NARROW)
        assertEquals(0.68f, renderer.spillPlace()[2], 1e-6f)
    }

    private fun onGlThread(block: () -> Unit) = thread(block = block).join()

    private class CountingMotion : MotionPort {
        var closed = false

        override fun controls(values: FloatArray) = Unit

        override fun gap() = Unit

        override fun look(values: FloatArray) = Unit

        override fun track(key: String, playing: Boolean, loudness: Float) = Unit

        override fun artwork(pixels: ArtworkPixels): Boolean = true

        override fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean = true

        override fun close() {
            closed = true
        }
    }

    private class CountingLayer : LayerPort {
        var closed = false

        override fun draw(snapshot: FloatArray) = Unit

        override fun close() {
            closed = true
        }
    }

    private companion object {
        const val BULB_SIDE = 960
        const val SCREEN_WIDTH = 1220
        const val SCREEN_HEIGHT = 2200
        const val NARROW = 600
    }
}
