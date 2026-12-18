package dev.proflyder.home.feature.music.presentation

import android.os.Bundle
import com.google.android.material.color.MaterialColors
import com.google.android.material.slider.Slider
import dev.proflyder.home.core.presentation.ScreenFragment
import androidx.fragment.app.activityViewModels
import dev.proflyder.home.core.ui.injectedViewModelFactory
import dev.proflyder.home.core.ui.applySystemBarsPadding
import dev.proflyder.home.feature.music.bulb.HeroSwitch
import dev.proflyder.home.feature.music.bulb.bulbHeroIn
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding

internal class MusicFragment :
    ScreenFragment<FragmentMusicBinding, MusicUiState, MusicIntent, MusicEvent>(FragmentMusicBinding.Companion::inflate) {
    override val viewModel: MusicViewModel by activityViewModels { requireContext().injectedViewModelFactory() }

    override fun onViewReady(binding: FragmentMusicBinding, savedInstanceState: Bundle?) {
        val screen = MusicScreenView(binding)
        binding.root.applySystemBarsPadding()
        binding.musicRetry.setOnClickListener { dispatch(MusicIntent.Retry) }
        val background = MaterialColors.getColor(binding.root, com.google.android.material.R.attr.colorSurface)
        val hero = HeroSwitch(bulbHeroIn(binding.musicBulb, binding.musicBulbPoster, background, viewModel.motion), ::heroShown)
        viewLifecycleOwner.lifecycle.addObserver(hero)
        render(MusicUiState::mode, screen::renderMode)
        render({ it.mode to it.failure }) { (mode, failure) -> screen.renderMessage(mode, failure) }
        render(MusicUiState::bulb, hero::show)
        render({ it.mode == MusicMode.PLAYING && it.sheet == PlayerSheet.COLLAPSED }, hero::setWanted)
    }

    override fun onEvent(event: MusicEvent) {
        when (event) {
            is MusicEvent.CommandFailed -> showFailure(event.failure)
        }
    }

    private fun heroShown(shown: Boolean) = dispatch(MusicIntent.HeroShown(shown))
}

internal fun Slider.onDrag(started: () -> Unit, moved: (Float) -> Unit, finished: (Float) -> Unit) {
    addOnSliderTouchListener(SliderDrag(started, finished))
    addOnChangeListener { _, value, fromUser -> if (fromUser) moved(value) }
}

private class SliderDrag(
    private val started: () -> Unit,
    private val finished: (Float) -> Unit,
) : Slider.OnSliderTouchListener {
    override fun onStartTrackingTouch(slider: Slider) = started()

    override fun onStopTrackingTouch(slider: Slider) = finished(slider.value)
}
