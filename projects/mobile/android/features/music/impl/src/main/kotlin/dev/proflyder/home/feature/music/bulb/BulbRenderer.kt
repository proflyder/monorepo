package dev.proflyder.home.feature.music.bulb

import android.content.res.AssetManager
import android.graphics.Color
import android.opengl.GLES30
import android.opengl.GLSurfaceView
import app.bulb.BulbLayer
import app.bulb.Motion
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10

internal interface LayerPort : AutoCloseable {
    fun draw(snapshot: FloatArray)
}

internal fun interface SpillPort {
    fun place(snapshot: FloatArray, place: FloatArray, output: FloatArray)
}

internal class BulbRenderer(
    private val assets: AssetManager,
    private val background: Int,
    private val bulbSide: Int,
    private val live: LiveControls,
    private val look: BulbLook = BulbLook(),
    private val motions: () -> MotionPort = { NativeMotion(Motion.external()) },
    private val layers: (AssetManager) -> LayerPort = ::NativeLayer,
    private val spills: (AssetManager) -> LayerPort = ::NativeSpillLayer,
    private val spillPort: SpillPort = SpillPort { snapshot, place, output -> Motion.spill(snapshot, place, output) },
    private val now: () -> Long = System::nanoTime,
) : GLSurfaceView.Renderer {
    @Volatile
    var scene: BulbScene = BulbScene()

    private var timeline: BulbTimeline? = null
    private var owner: Thread? = null
    private var layer: LayerPort? = null
    private var spill: LayerPort? = null
    private var width = 1
    private var height = 1
    private val place = FloatArray(PLACE)
    private val lit = FloatArray(BulbTimeline.SNAPSHOT)

    override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
        closeLayers()
        layer = layers(assets)
        spill = spills.takeIf { look.reflections }?.invoke(assets)
        prepare()
    }

    override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
        this.width = width.coerceAtLeast(1)
        this.height = height.coerceAtLeast(1)
    }

    override fun onDrawFrame(gl: GL10?) {
        GLES30.glClearColor(channel(Color.red(background)), channel(Color.green(background)), channel(Color.blue(background)), 1f)
        GLES30.glViewport(0, 0, width, height)
        GLES30.glClear(GLES30.GL_COLOR_BUFFER_BIT)
        val drawn = layer ?: layers(assets).also { layer = it }
        val snapshot = prepare().advance(scene, now(), SQUARE) ?: return
        spill?.let { drawSpill(it, snapshot) }
        val side = fittedSide()
        GLES30.glViewport((width - side) / 2, (height - side) / 2, side, side)
        drawn.draw(snapshot)
    }

    fun spillPlace(): FloatArray {
        place[RADIUS_SLOT] = BULB_RADIUS * fittedSide() / height
        place[ASPECT_SLOT] = width.toFloat() / height
        return place
    }

    private fun fittedSide(): Int = minOf(bulbSide, width, height)

    fun release() {
        timeline?.takeIf { owner === Thread.currentThread() }?.close()
        timeline = null
        owner = null
        closeLayers()
    }

    private fun drawSpill(target: LayerPort, snapshot: FloatArray) {
        spillPort.place(snapshot, spillPlace(), lit)
        target.draw(lit)
    }

    private fun closeLayers() {
        layer?.close()
        layer = null
        spill?.close()
        spill = null
    }

    private fun prepare(): BulbTimeline {
        val thread = Thread.currentThread()
        val current = timeline?.takeIf { owner === thread }
        if (current != null) return current
        owner = thread
        return BulbTimeline(motions(), live, look).also { timeline = it }
    }

    private fun channel(value: Int): Float = value / CHANNEL_MAX

    private companion object {
        const val CHANNEL_MAX = 255f
        const val SQUARE = 1f
        const val PLACE = 4
        const val RADIUS_SLOT = 2
        const val ASPECT_SLOT = 3
        const val BULB_RADIUS = 0.68f
    }
}

private class NativeMotion(private val motion: Motion) : MotionPort {
    override fun controls(values: FloatArray) = motion.controls(values)

    override fun gap() = motion.gap()

    override fun look(values: FloatArray) = motion.look(values)

    override fun track(key: String, playing: Boolean, loudness: Float) = motion.track(key, playing, loudness)

    override fun artwork(pixels: ArtworkPixels): Boolean = motion.artwork(pixels.argb, pixels.side, pixels.side)

    override fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean = motion.sample(timeUs, aspect, output)

    override fun close() = motion.close()
}

private class NativeLayer(assets: AssetManager) : LayerPort by LayerAdapter(BulbLayer(assets))

private class NativeSpillLayer(assets: AssetManager) : LayerPort by LayerAdapter(BulbLayer.spill(assets))

private class LayerAdapter(private val layer: BulbLayer) : LayerPort {
    override fun draw(snapshot: FloatArray) = layer.draw(snapshot)

    override fun close() = layer.close()
}
