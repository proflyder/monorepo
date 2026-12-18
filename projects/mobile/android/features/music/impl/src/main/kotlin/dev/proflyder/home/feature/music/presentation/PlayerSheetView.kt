package dev.proflyder.home.feature.music.presentation

import android.view.View
import androidx.core.view.isVisible
import com.google.android.material.bottomsheet.BottomSheetBehavior
import dev.proflyder.home.feature.music.impl.databinding.ViewNowPlayingBinding

internal class PlayerSheetView(
    private val overlay: View,
    sheet: View,
    private val full: ViewNowPlayingBinding,
) {
    private val behavior = BottomSheetBehavior.from(sheet).apply { state = BottomSheetBehavior.STATE_HIDDEN }

    val expanded: Boolean get() = behavior.state == BottomSheetBehavior.STATE_EXPANDED

    fun bind(onSheet: (PlayerSheet) -> Unit) {
        full.fullCollapse.setOnClickListener { onSheet(PlayerSheet.COLLAPSED) }
        behavior.addBottomSheetCallback(SheetCallback(onSheet, ::reveal, ::settled))
    }

    fun renderSheet(sheet: PlayerSheet) {
        val target = if (sheet == PlayerSheet.EXPANDED) BottomSheetBehavior.STATE_EXPANDED else BottomSheetBehavior.STATE_HIDDEN
        if (target == BottomSheetBehavior.STATE_EXPANDED) overlay.isVisible = true
        if (behavior.state != target) behavior.state = target
        if (target == BottomSheetBehavior.STATE_EXPANDED) reveal(1f)
    }

    private fun settled(state: Int) {
        if (state == BottomSheetBehavior.STATE_HIDDEN) overlay.isVisible = false
    }

    private fun reveal(progress: Float) {
        val artwork = full.fullArtworkCard
        val scale = ARTWORK_START_SCALE + (1f - ARTWORK_START_SCALE) * progress
        artwork.scaleX = scale
        artwork.scaleY = scale
    }

    private class SheetCallback(
        private val onSheet: (PlayerSheet) -> Unit,
        private val onSlide: (Float) -> Unit,
        private val onSettled: (Int) -> Unit,
    ) : BottomSheetBehavior.BottomSheetCallback() {
        override fun onStateChanged(bottomSheet: View, newState: Int) {
            onSettled(newState)
            sheetOf(newState)?.let(onSheet)
        }

        override fun onSlide(bottomSheet: View, slideOffset: Float) = onSlide((slideOffset + 1f).coerceIn(0f, 1f))

        private fun sheetOf(state: Int): PlayerSheet? = when (state) {
            BottomSheetBehavior.STATE_EXPANDED -> PlayerSheet.EXPANDED
            BottomSheetBehavior.STATE_HIDDEN, BottomSheetBehavior.STATE_COLLAPSED -> PlayerSheet.COLLAPSED
            else -> null
        }
    }

    private companion object {
        const val ARTWORK_START_SCALE = 0.6f
    }
}
