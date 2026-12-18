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

internal class BulbRenderer(
    private val assets: AssetManager,
    private val background: Int,
    private val live: LiveControls,
    private val motions: () -> MotionPort = ::NativeMotion,
    private val layers: (AssetManager) -> LayerPort = ::NativeLayer,
    private val now: () -> Long = System::nanoTime,
) : GLSurfaceView.Renderer {
    @Volatile
    var scene: BulbScene = BulbScene()

    private var timeline: BulbTimeline? = null
    private var owner: Thread? = null
    private var layer: LayerPort? = null
    private var aspect = 1f

    override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
        layer?.close()
        layer = layers(assets)
        prepare()
    }

    override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
        GLES30.glViewport(0, 0, width, height)
        aspect = width.toFloat() / height.coerceAtLeast(1)
    }

    override fun onDrawFrame(gl: GL10?) {
        GLES30.glClearColor(channel(Color.red(background)), channel(Color.green(background)), channel(Color.blue(background)), 1f)
        GLES30.glClear(GLES30.GL_COLOR_BUFFER_BIT)
        val drawn = layer ?: layers(assets).also { layer = it }
        val snapshot = prepare().advance(scene, now(), aspect) ?: return
        drawn.draw(snapshot)
    }

    fun release() {
        timeline?.takeIf { owner === Thread.currentThread() }?.close()
        timeline = null
        owner = null
        layer?.close()
        layer = null
    }

    private fun prepare(): BulbTimeline {
        val thread = Thread.currentThread()
        val current = timeline?.takeIf { owner === thread }
        if (current != null) return current
        owner = thread
        return BulbTimeline(motions(), live).also { timeline = it }
    }

    private fun channel(value: Int): Float = value / CHANNEL_MAX

    private companion object {
        const val CHANNEL_MAX = 255f
    }
}

private class NativeMotion(private val motion: Motion = Motion.external()) : MotionPort {
    override fun controls(values: FloatArray) = motion.controls(values)

    override fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean = motion.sample(timeUs, aspect, output)

    override fun close() = motion.close()
}

private class NativeLayer(assets: AssetManager) : LayerPort {
    private val layer = BulbLayer(assets)

    override fun draw(snapshot: FloatArray) = layer.draw(snapshot)

    override fun close() = layer.close()
}
