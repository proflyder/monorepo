package dev.proflyder.home.feature.music.presentation

import dev.proflyder.home.core.ui.applySystemBarsPadding
import dev.proflyder.home.feature.music.data.Cover
import dev.proflyder.home.feature.music.impl.databinding.ViewNowPlayingBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerOverlayBinding

internal class FullPlayerView(binding: ViewPlayerOverlayBinding) {
    val full: ViewNowPlayingBinding = ViewNowPlayingBinding.bind(binding.playerFull)
    private val part = NowPlayingView(full)
    val sheet = PlayerSheetView(binding.root, binding.playerSheet, full)

    init {
        full.root.applySystemBarsPadding()
    }

    fun bind(dispatch: (MusicIntent) -> Unit) {
        sheet.bind { dispatch(if (it == PlayerSheet.EXPANDED) MusicIntent.Expand else MusicIntent.Collapse) }
        full.fullPlayPause.setOnClickListener { dispatch(MusicIntent.PlayPause) }
        full.fullNext.setOnClickListener { dispatch(MusicIntent.Next) }
        full.fullPrevious.setOnClickListener { dispatch(MusicIntent.Previous) }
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

    fun render(state: MusicUiState) {
        renderTrack(state.track)
        renderCover(state.cover)
        renderTransport(state.transport)
        renderProgress(state.progress)
        renderVolume(state.volume)
        sheet.renderSheet(if (state.mode == MusicMode.PLAYING) state.sheet else PlayerSheet.COLLAPSED)
    }

    fun renderTrack(track: TrackUi) = part.renderTrack(track)

    fun renderCover(cover: Cover?) = part.renderCover(cover)

    fun renderTransport(transport: TransportUi) = part.renderTransport(transport)

    fun renderProgress(progress: ProgressUi) = part.renderProgress(progress)

    fun renderVolume(volume: VolumeUi) = part.renderVolume(volume)
}
