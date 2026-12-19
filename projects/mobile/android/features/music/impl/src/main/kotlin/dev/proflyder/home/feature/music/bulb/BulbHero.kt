package dev.proflyder.home.feature.music.bulb

import android.app.ActivityManager
import android.content.Context
import android.opengl.GLSurfaceView
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.annotation.ColorInt
import dev.proflyder.home.feature.music.impl.R

internal interface BulbHero {
    fun show(scene: BulbScene)

    fun setActive(active: Boolean)

    fun release()
}

internal fun bulbHeroIn(
    host: FrameLayout,
    poster: ImageView,
    @ColorInt background: Int,
    live: LiveControls,
): BulbHero = when {
    supportsBulb(host.context) -> GlBulbHero(host, poster, background, live)
    else -> PosterBulbHero(poster)
}

private fun lookOf(context: Context): BulbLook =
    BulbLook(reflections = context.resources.getBoolean(R.bool.music_bulb_reflections))

private fun bulbSideOf(context: Context): Int = context.resources.getDimensionPixelSize(R.dimen.music_bulb_size)

private fun supportsBulb(context: Context): Boolean {
    val manager = context.getSystemService(ActivityManager::class.java) ?: return false
    if (manager.deviceConfigurationInfo.reqGlEsVersion < GLES_3) return false
    return runCatching { System.loadLibrary(BRIDGE) }.isSuccess
}

private const val GLES_3 = 0x30000
private const val BRIDGE = "bulb_bridge"

private class GlBulbHero(private val host: FrameLayout, poster: ImageView, background: Int, live: LiveControls) : BulbHero {
    private val renderer = BulbRenderer(host.context.assets, background, bulbSideOf(host.context), live, lookOf(host.context))
    private val view = GLSurfaceView(host.context).apply {
        setEGLContextClientVersion(GLES_VERSION)
        setEGLConfigChooser(COLOR_BITS, COLOR_BITS, COLOR_BITS, COLOR_BITS, 0, 0)
        preserveEGLContextOnPause = true
        setRenderer(renderer)
        renderMode = GLSurfaceView.RENDERMODE_WHEN_DIRTY
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        host.addView(this, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        onPause()
    }

    init {
        poster.visibility = View.GONE
    }
    private var active = false

    override fun show(scene: BulbScene) {
        renderer.scene = scene
        view.renderMode = if (scene.playing) GLSurfaceView.RENDERMODE_CONTINUOUSLY else GLSurfaceView.RENDERMODE_WHEN_DIRTY
        view.requestRender()
    }

    override fun setActive(active: Boolean) {
        if (active == this.active) return
        this.active = active
        if (active) view.onResume() else pause()
    }

    override fun release() {
        setActive(false)
        host.removeView(view)
    }

    private fun pause() {
        view.queueEvent(renderer::release)
        view.onPause()
    }

    private companion object {
        const val GLES_VERSION = 3
        const val COLOR_BITS = 8
    }
}

private class PosterBulbHero(private val poster: ImageView) : BulbHero {
    override fun show(scene: BulbScene) = Unit

    override fun setActive(active: Boolean) = Unit

    override fun release() = Unit
}
