package dev.proflyder.home.feature.music.presentation

import android.content.Context
import android.text.format.DateUtils
import androidx.core.view.isVisible
import com.google.android.material.button.MaterialButton
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.impl.R
import dev.proflyder.home.feature.music.impl.databinding.ViewNowPlayingBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerBarBinding

internal interface PlayerPart {
    fun renderTrack(track: TrackUi)

    fun renderArtwork(artwork: Artwork?)

    fun renderTransport(transport: TransportUi)

    fun renderProgress(progress: ProgressUi)

    fun renderVolume(volume: VolumeUi) = Unit
}

internal class PlayerBarView(private val binding: ViewPlayerBarBinding) : PlayerPart {
    override fun renderTrack(track: TrackUi) {
        binding.barTitle.text = track.title
        binding.barArtist.text = track.subtitle()
        binding.barArtist.isVisible = track.subtitle().isNotEmpty()
    }

    override fun renderArtwork(artwork: Artwork?) = binding.barArtwork.showArtwork(artwork)

    override fun renderTransport(transport: TransportUi) = binding.barPlayPause.showPlayPause(transport)

    override fun renderProgress(progress: ProgressUi) {
        binding.barProgress.setProgressCompat(progress.permille(), false)
    }
}

internal class NowPlayingView(private val binding: ViewNowPlayingBinding) : PlayerPart {
    override fun renderTrack(track: TrackUi) {
        binding.fullTitle.text = track.title
        binding.fullArtist.text = track.subtitle()
        binding.fullArtist.isVisible = track.subtitle().isNotEmpty()
    }

    override fun renderArtwork(artwork: Artwork?) = binding.fullArtwork.showArtwork(artwork)

    override fun renderTransport(transport: TransportUi) {
        binding.fullPlayPause.showPlayPause(transport)
        binding.fullNext.isEnabled = transport.canNext
        binding.fullPrevious.isEnabled = transport.canPrevious
    }

    override fun renderProgress(progress: ProgressUi) {
        val duration = progress.durationMs.coerceAtLeast(1)
        binding.fullProgress.valueTo = duration.toFloat()
        binding.fullProgress.value = progress.positionMs.coerceIn(0, duration).toFloat()
        binding.fullProgress.isEnabled = progress.seekable
        binding.fullElapsed.text = formatTime(progress.positionMs)
        binding.fullDuration.text = formatTime(progress.durationMs)
        binding.fullDuration.isVisible = progress.durationMs > 0
    }

    override fun renderVolume(volume: VolumeUi) {
        binding.fullVolume.value = volume.level.coerceIn(0, MAX_VOLUME).toFloat()
        binding.fullVolume.isEnabled = volume.enabled
    }
}

internal fun MaterialButton.showPlayPause(transport: TransportUi) {
    setIconResource(if (transport.playing) R.drawable.music_ic_pause else R.drawable.music_ic_play)
    contentDescription = context.playPauseLabel(transport.playing)
    isEnabled = transport.canPlayPause
}

private fun Context.playPauseLabel(playing: Boolean): String = getString(if (playing) R.string.music_pause else R.string.music_play)

private fun TrackUi.subtitle(): String = artist.ifEmpty { album }

private fun ProgressUi.permille(): Int =
    if (durationMs <= 0) 0 else (positionMs.coerceIn(0, durationMs) * PERMILLE / durationMs).toInt()

private fun formatTime(ms: Long): String = DateUtils.formatElapsedTime(ms / MILLIS_PER_SECOND)

private const val MAX_VOLUME = 100
private const val MILLIS_PER_SECOND = 1000L
private const val PERMILLE = 1000L
