package dev.proflyder.home.feature.music.presentation

import androidx.core.view.isVisible
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding

internal class MusicScreenView(private val binding: FragmentMusicBinding) {
    private val context get() = binding.root.context

    fun render(state: MusicUiState) {
        renderMode(state.mode)
        renderMessage(state.mode, state.failure)
    }

    fun renderMode(mode: MusicMode) {
        val playing = mode == MusicMode.PLAYING
        binding.musicLoading.isVisible = mode == MusicMode.LOADING
        binding.musicBulb.isVisible = playing
        binding.musicMessage.isVisible = mode != MusicMode.LOADING && !playing
    }

    fun renderMessage(mode: MusicMode, failure: RemoteFailure?) {
        val message = musicMessageOf(mode) ?: return
        binding.musicMessageIcon.setImageResource(message.icon)
        binding.musicMessageTitle.setText(message.title)
        binding.musicMessageHint.text = message.hint?.let(context::getString) ?: failure?.userMessage(context)
        binding.musicRetry.isVisible = message.retry
    }
}
