package dev.proflyder.home.feature.music.presentation

import androidx.core.view.isVisible
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewNowPlayingBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerBarBinding

internal class MusicScreenView(private val binding: FragmentMusicBinding) {
    private val context get() = binding.root.context
    val bar: ViewPlayerBarBinding = ViewPlayerBarBinding.bind(binding.musicBar)
    val full: ViewNowPlayingBinding = ViewNowPlayingBinding.bind(binding.musicFull)
    private val parts: List<PlayerPart> = listOf(PlayerBarView(bar), NowPlayingView(full))
    val sheet = PlayerSheetView(binding.musicSheet, bar, full)

    fun render(state: MusicUiState) {
        renderMode(state.mode)
        renderMessage(state.mode, state.failure)
        renderTrack(state.track)
        renderArtwork(state.artwork)
        renderTransport(state.transport)
        renderProgress(state.progress)
        renderVolume(state.volume)
        sheet.renderSheet(state.sheet)
    }

    fun renderMode(mode: MusicMode) {
        val playing = mode == MusicMode.PLAYING
        binding.musicLoading.isVisible = mode == MusicMode.LOADING
        binding.musicBulb.isVisible = playing
        binding.musicSheet.isVisible = playing
        binding.musicMessage.isVisible = mode != MusicMode.LOADING && !playing
    }

    fun renderMessage(mode: MusicMode, failure: RemoteFailure?) {
        val message = musicMessageOf(mode) ?: return
        binding.musicMessageIcon.setImageResource(message.icon)
        binding.musicMessageTitle.setText(message.title)
        binding.musicMessageHint.text = message.hint?.let(context::getString) ?: failure?.userMessage(context)
        binding.musicRetry.isVisible = message.retry
    }

    fun renderTrack(track: TrackUi) = parts.forEach { it.renderTrack(track) }

    fun renderArtwork(artwork: Artwork?) = parts.forEach { it.renderArtwork(artwork) }

    fun renderTransport(transport: TransportUi) = parts.forEach { it.renderTransport(transport) }

    fun renderProgress(progress: ProgressUi) = parts.forEach { it.renderProgress(progress) }

    fun renderVolume(volume: VolumeUi) = parts.forEach { it.renderVolume(volume) }
}
