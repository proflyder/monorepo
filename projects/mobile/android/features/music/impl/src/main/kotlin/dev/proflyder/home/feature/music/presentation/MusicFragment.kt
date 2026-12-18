package dev.proflyder.home.feature.music.presentation

import android.os.Bundle
import androidx.activity.OnBackPressedCallback
import com.google.android.material.color.MaterialColors
import com.google.android.material.slider.Slider
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.tabViewModels
import dev.proflyder.home.feature.music.bulb.HeroSwitch
import dev.proflyder.home.feature.music.bulb.bulbHeroIn
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding

internal class MusicFragment :
    ScreenFragment<FragmentMusicBinding, MusicUiState, MusicIntent, MusicEvent>(FragmentMusicBinding.Companion::inflate) {
    override val viewModel: MusicViewModel by tabViewModels()

    override fun onViewReady(binding: FragmentMusicBinding, savedInstanceState: Bundle?) {
        val screen = MusicScreenView(binding)
        bindControls(binding, screen)
        val back = collapseOnBack()
        val background = MaterialColors.getColor(binding.root, com.google.android.material.R.attr.colorSurface)
        val hero = HeroSwitch(bulbHeroIn(binding.musicBulb, binding.musicBulbPoster, background))
        viewLifecycleOwner.lifecycle.addObserver(hero)
        render(MusicUiState::mode, screen::renderMode)
        render({ it.mode to it.failure }) { (mode, failure) -> screen.renderMessage(mode, failure) }
        render(MusicUiState::track, screen::renderTrack)
        render(MusicUiState::artwork, screen::renderArtwork)
        render(MusicUiState::transport, screen::renderTransport)
        render(MusicUiState::progress, screen::renderProgress)
        render(MusicUiState::volume, screen::renderVolume)
        render(MusicUiState::sheet, screen.sheet::renderSheet)
        render(MusicUiState::sheet) { back.isEnabled = it == PlayerSheet.EXPANDED }
        render(MusicUiState::bulb, hero::show)
        render({ it.mode == MusicMode.PLAYING && it.sheet == PlayerSheet.COLLAPSED }, hero::setWanted)
    }

    override fun onEvent(event: MusicEvent) {
        when (event) {
            is MusicEvent.CommandFailed -> showFailure(event.failure)
        }
    }

    private fun collapseOnBack(): OnBackPressedCallback {
        val callback = object : OnBackPressedCallback(false) {
            override fun handleOnBackPressed() = dispatch(MusicIntent.Collapse)
        }
        requireActivity().onBackPressedDispatcher.addCallback(viewLifecycleOwner, callback)
        return callback
    }

    private fun bindControls(binding: FragmentMusicBinding, screen: MusicScreenView) {
        val full = screen.full
        screen.sheet.bind { sheet -> dispatch(if (sheet == PlayerSheet.EXPANDED) MusicIntent.Expand else MusicIntent.Collapse) }
        screen.bar.barPlayPause.setOnClickListener { dispatch(MusicIntent.PlayPause) }
        full.fullPlayPause.setOnClickListener { dispatch(MusicIntent.PlayPause) }
        full.fullNext.setOnClickListener { dispatch(MusicIntent.Next) }
        full.fullPrevious.setOnClickListener { dispatch(MusicIntent.Previous) }
        binding.musicRetry.setOnClickListener { dispatch(MusicIntent.Retry) }
        full.fullProgress.onDrag(
            started = { dispatch(MusicIntent.SeekStarted) },
            moved = { dispatch(MusicIntent.SeekMoved(it.toLong())) },
            finished = { dispatch(MusicIntent.SeekFinished(it.toLong())) },
        )
        full.fullVolume.onDrag(
            started = { dispatch(MusicIntent.VolumeStarted) },
            moved = { dispatch(MusicIntent.VolumeMoved(it.toInt())) },
            finished = { dispatch(MusicIntent.VolumeFinished(it.toInt())) },
        )
    }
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
