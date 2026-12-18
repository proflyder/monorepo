package dev.proflyder.home.feature.music.presentation

import android.view.View
import androidx.core.view.isVisible
import com.google.android.material.bottomsheet.BottomSheetBehavior
import dev.proflyder.home.feature.music.impl.databinding.ViewNowPlayingBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerBarBinding

internal class PlayerSheetView(
    sheet: View,
    private val bar: ViewPlayerBarBinding,
    private val full: ViewNowPlayingBinding,
) {
    private val behavior = BottomSheetBehavior.from(sheet)

    fun bind(onSheet: (PlayerSheet) -> Unit) {
        bar.root.setOnClickListener { onSheet(PlayerSheet.EXPANDED) }
        full.fullCollapse.setOnClickListener { onSheet(PlayerSheet.COLLAPSED) }
        behavior.addBottomSheetCallback(SheetCallback(onSheet, ::reveal))
    }

    fun renderSheet(sheet: PlayerSheet) {
        val target = if (sheet == PlayerSheet.EXPANDED) BottomSheetBehavior.STATE_EXPANDED else BottomSheetBehavior.STATE_COLLAPSED
        if (behavior.state != target) behavior.state = target
        reveal(if (sheet == PlayerSheet.EXPANDED) 1f else 0f)
    }

    private fun reveal(progress: Float) {
        bar.root.alpha = (1f - progress * BAR_FADE_SPEED).coerceIn(0f, 1f)
        bar.root.isVisible = bar.root.alpha > 0f
        full.root.alpha = ((progress - FULL_FADE_START) / (1f - FULL_FADE_START)).coerceIn(0f, 1f)
        full.root.isVisible = progress > 0f
        val artwork = full.fullArtworkCard
        val scale = ARTWORK_START_SCALE + (1f - ARTWORK_START_SCALE) * progress
        artwork.scaleX = scale
        artwork.scaleY = scale
    }

    private class SheetCallback(
        private val onSheet: (PlayerSheet) -> Unit,
        private val onSlide: (Float) -> Unit,
    ) : BottomSheetBehavior.BottomSheetCallback() {
        override fun onStateChanged(bottomSheet: View, newState: Int) {
            sheetOf(newState)?.let(onSheet)
        }

        override fun onSlide(bottomSheet: View, slideOffset: Float) = onSlide(slideOffset.coerceIn(0f, 1f))

        private fun sheetOf(state: Int): PlayerSheet? = when (state) {
            BottomSheetBehavior.STATE_EXPANDED -> PlayerSheet.EXPANDED
            BottomSheetBehavior.STATE_COLLAPSED -> PlayerSheet.COLLAPSED
            else -> null
        }
    }

    private companion object {
        const val BAR_FADE_SPEED = 4f
        const val FULL_FADE_START = 0.2f
        const val ARTWORK_START_SCALE = 0.6f
    }
}
