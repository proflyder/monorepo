package dev.proflyder.home.feature.music.bulb

import android.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import kotlin.concurrent.thread
import kotlin.math.PI

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BulbRendererTest {
    private val motions = mutableListOf<CountingMotion>()
    private val layers = mutableListOf<CountingLayer>()
    private val renderer = BulbRenderer(
        assets = RuntimeEnvironment.getApplication().assets,
        background = Color.BLACK,
        live = LiveControls { false },
        motions = { CountingMotion().also(motions::add) },
        layers = { CountingLayer().also(layers::add) },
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
    fun tintRotatesTheFirstThreeColorsAroundTheGreyAxis() {
        val palette = BulbPalette(listOf(Color.RED, Color.GREEN, Color.BLUE, Color.WHITE))
        val snapshot = FloatArray(SNAPSHOT)
        snapshot[HUE_SLOT] = (2 * PI / 3).toFloat()
        palette.writeTinted(snapshot)
        assertColor(listOf(0f, 1f, 0f), snapshot, 48)
        assertColor(listOf(0f, 0f, 1f), snapshot, 52)
        assertColor(listOf(1f, 0f, 0f), snapshot, 56)
        assertColor(listOf(1f, 1f, 1f), snapshot, 60)
        snapshot[HUE_SLOT] = 0f
        palette.writeTinted(snapshot)
        assertColor(listOf(1f, 0f, 0f), snapshot, 48)
    }

    private fun assertColor(expected: List<Float>, snapshot: FloatArray, slot: Int) {
        expected.forEachIndexed { index, value -> assertEquals(value, snapshot[slot + index], TOLERANCE) }
    }

    private fun onGlThread(block: () -> Unit) = thread(block = block).join()

    private class CountingMotion : MotionPort {
        var closed = false

        override fun controls(values: FloatArray) = Unit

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
        const val SNAPSHOT = 64
        const val HUE_SLOT = 15
        const val TOLERANCE = 1e-5f
    }
}
