package dev.proflyder.home.feature.chat.presentation

import android.animation.ValueAnimator
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.Drawable
import android.view.View
import androidx.core.animation.doOnEnd
import androidx.core.graphics.drawable.toDrawable
import com.google.android.material.R as MaterialR
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding

internal class ChatPaletteScrim(private val binding: FragmentChatBinding) {
    private val pills: List<View>
        get() = with(binding) { listOf(chatBackPill, chatTitlePill, chatSessionActionPill, chatActionsPill, chatInputPill) }
    private val originals = mutableMapOf<View, Drawable?>()
    private val scrims = mutableMapOf<View, ColorDrawable>()
    private var shown = false
    private var animator: ValueAnimator? = null

    fun show(visible: Boolean) {
        if (visible == shown) return
        shown = visible
        animator?.cancel()
        val drawables = pills.map { it.scrim() }
        val target = if (visible) OPAQUE else 0
        when (binding.root.isAttachedToWindow) {
            true -> animate(drawables, target)
            false -> settle(drawables, target)
        }
    }

    private fun animate(drawables: List<ColorDrawable>, target: Int) {
        animator = ValueAnimator.ofInt(drawables.first().alpha, target).apply {
            duration = binding.root.resources.getInteger(android.R.integer.config_shortAnimTime).toLong()
            addUpdateListener { update -> drawables.forEach { it.alpha = update.animatedValue as Int } }
            doOnEnd { settle(drawables, target) }
            start()
        }
    }

    private fun settle(drawables: List<ColorDrawable>, target: Int) {
        drawables.forEach { it.alpha = target }
        if (target == 0) restore()
    }

    private fun restore() {
        originals.forEach { (pill, original) -> pill.background = original }
        originals.clear()
        scrims.clear()
    }

    private fun View.scrim(): ColorDrawable = scrims.getOrPut(this) {
        MaterialColors.getColor(binding.root, MaterialR.attr.colorSurface).toDrawable().also {
            it.alpha = 0
            originals[this] = background
            background = it
        }
    }

    private companion object {
        const val OPAQUE = 255
    }
}
