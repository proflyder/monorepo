package dev.proflyder.home.feature.music.presentation

import android.text.format.DateUtils
import androidx.core.view.isVisible
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.impl.R
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding

internal class MusicScreenView(private val binding: FragmentMusicBinding) {
    private val context get() = binding.root.context

    fun render(state: MusicUiState) {
        renderMode(state.mode)
        renderMessage(state.mode, state.failure)
        renderTrack(state.track)
        renderArtwork(state.artwork)
        renderTransport(state.transport)
        renderProgress(state.progress)
        renderVolume(state.volume)
    }

    fun renderMode(mode: MusicMode) {
        binding.musicLoading.isVisible = mode == MusicMode.LOADING
        binding.musicPlayer.isVisible = mode == MusicMode.PLAYING
        binding.musicMessage.isVisible = mode != MusicMode.LOADING && mode != MusicMode.PLAYING
    }

    fun renderMessage(mode: MusicMode, failure: RemoteFailure?) {
        val message = musicMessageOf(mode) ?: return
        binding.musicMessageIcon.setImageResource(message.icon)
        binding.musicMessageTitle.setText(message.title)
        binding.musicMessageHint.text = message.hint?.let(context::getString) ?: failure?.userMessage(context)
        binding.musicRetry.isVisible = message.retry
    }

    fun renderTrack(track: TrackUi) {
        binding.musicTrackTitle.text = track.title
        binding.musicTrackArtist.text = track.artist.ifEmpty { track.album }
        binding.musicTrackArtist.isVisible = track.artist.isNotEmpty() || track.album.isNotEmpty()
    }

    fun renderArtwork(artwork: Artwork?) {
        binding.musicArtwork.showArtwork(artwork)
    }

    fun renderTransport(transport: TransportUi) {
        binding.musicPlayPause.setIconResource(if (transport.playing) R.drawable.music_ic_pause else R.drawable.music_ic_play)
        binding.musicPlayPause.contentDescription = context.getString(if (transport.playing) R.string.music_pause else R.string.music_play)
        binding.musicPlayPause.isEnabled = transport.canPlayPause
        binding.musicNext.isEnabled = transport.canNext
        binding.musicPrevious.isEnabled = transport.canPrevious
    }

    fun renderProgress(progress: ProgressUi) {
        val duration = progress.durationMs.coerceAtLeast(1)
        binding.musicProgress.valueTo = duration.toFloat()
        binding.musicProgress.value = progress.positionMs.coerceIn(0, duration).toFloat()
        binding.musicProgress.isEnabled = progress.seekable
        binding.musicElapsed.text = formatTime(progress.positionMs)
        binding.musicDuration.text = formatTime(progress.durationMs)
        binding.musicDuration.isVisible = progress.durationMs > 0
    }

    fun renderVolume(volume: VolumeUi) {
        binding.musicVolume.value = volume.level.coerceIn(0, MAX_VOLUME).toFloat()
        binding.musicVolume.isEnabled = volume.enabled
    }

    private fun formatTime(ms: Long): String = DateUtils.formatElapsedTime(ms / MILLIS_PER_SECOND)

    private companion object {
        const val MAX_VOLUME = 100
        const val MILLIS_PER_SECOND = 1000L
    }
}
