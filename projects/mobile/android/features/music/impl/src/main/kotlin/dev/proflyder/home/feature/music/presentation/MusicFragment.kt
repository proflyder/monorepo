package dev.proflyder.home.feature.music.presentation

import android.os.Bundle
import com.google.android.material.slider.Slider
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.tabViewModels
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding

internal class MusicFragment :
    ScreenFragment<FragmentMusicBinding, MusicUiState, MusicIntent, MusicEvent>(FragmentMusicBinding.Companion::inflate) {
    override val viewModel: MusicViewModel by tabViewModels()

    override fun onViewReady(binding: FragmentMusicBinding, savedInstanceState: Bundle?) {
        bindControls(binding)
        val screen = MusicScreenView(binding)
        render(MusicUiState::mode, screen::renderMode)
        render({ it.mode to it.failure }) { (mode, failure) -> screen.renderMessage(mode, failure) }
        render(MusicUiState::track, screen::renderTrack)
        render(MusicUiState::artwork, screen::renderArtwork)
        render(MusicUiState::transport, screen::renderTransport)
        render(MusicUiState::progress, screen::renderProgress)
        render(MusicUiState::volume, screen::renderVolume)
    }

    override fun onEvent(event: MusicEvent) {
        when (event) {
            is MusicEvent.CommandFailed -> showFailure(event.failure)
        }
    }

    private fun bindControls(binding: FragmentMusicBinding) {
        binding.musicPlayPause.setOnClickListener { dispatch(MusicIntent.PlayPause) }
        binding.musicNext.setOnClickListener { dispatch(MusicIntent.Next) }
        binding.musicPrevious.setOnClickListener { dispatch(MusicIntent.Previous) }
        binding.musicRetry.setOnClickListener { dispatch(MusicIntent.Retry) }
        binding.musicProgress.onDrag(
            started = { dispatch(MusicIntent.SeekStarted) },
            moved = { dispatch(MusicIntent.SeekMoved(it.toLong())) },
            finished = { dispatch(MusicIntent.SeekFinished(it.toLong())) },
        )
        binding.musicVolume.onDrag(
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
