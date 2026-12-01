package dev.proflyder.home.feature.chat.presentation

import android.animation.ValueAnimator
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.Drawable
import androidx.core.animation.doOnEnd
import androidx.core.graphics.drawable.toDrawable
import com.google.android.material.R as MaterialR
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding

internal class ChatPaletteScrim(private val binding: FragmentChatBinding) {
    private val pill get() = binding.chatInputPill
    private var original: Drawable? = null
    private var scrim: ColorDrawable? = null
    private var shown = false
    private var animator: ValueAnimator? = null

    fun show(visible: Boolean) {
        if (visible == shown) return
        shown = visible
        animator?.cancel()
        val drawable = scrim ?: install()
        val target = if (visible) OPAQUE else 0
        when (binding.root.isAttachedToWindow) {
            true -> animate(drawable, target)
            false -> settle(drawable, target)
        }
    }

    private fun animate(drawable: ColorDrawable, target: Int) {
        animator = ValueAnimator.ofInt(drawable.alpha, target).apply {
            duration = binding.root.resources.getInteger(android.R.integer.config_shortAnimTime).toLong()
            addUpdateListener { update -> drawable.alpha = update.animatedValue as Int }
            doOnEnd { settle(drawable, target) }
            start()
        }
    }

    private fun settle(drawable: ColorDrawable, target: Int) {
        drawable.alpha = target
        if (target == 0) restore()
    }

    private fun restore() {
        pill.background = original
        original = null
        scrim = null
    }

    private fun install(): ColorDrawable {
        val drawable = MaterialColors.getColor(binding.root, MaterialR.attr.colorSurface).toDrawable()
        drawable.alpha = 0
        original = pill.background
        pill.background = drawable
        scrim = drawable
        return drawable
    }

    private companion object {
        const val OPAQUE = 255
    }
}
