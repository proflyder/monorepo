package dev.proflyder.home.feature.music.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.runtime.tickerFlow
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.core.network.MotionClient
import dev.proflyder.home.feature.music.bulb.MotionFrames
import dev.proflyder.home.feature.music.data.Covers
import dev.proflyder.home.feature.music.data.StationMotionFeed
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.music.bulb.ArtworkLooks
import dev.proflyder.home.feature.music.bulb.SampledArtworkLooks
import kotlinx.coroutines.CoroutineDispatcher
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@OptIn(ExperimentalCoroutinesApi::class)
@Inject
internal class MusicViewModel(
    private val player: MusicPlayer,
    covers: Covers,
    private val clock: Clock,
    @IoDispatcher dispatcher: CoroutineDispatcher,
    motionClient: MotionClient,
    private val sheets: PlayerSheetState,
) : StateViewModel<MusicUiState, MusicIntent, MusicEvent>(MusicUiState()) {
    private val looks: ArtworkLooks = SampledArtworkLooks(dispatcher)
    private val drag = MutableStateFlow(UserDrag())
    private val heroShown = MutableStateFlow(false)

    val motion = MotionFrames()

    init {
        val look = covers.current.mapLatest(looks::lookOf)
        combine(player.state, look, drag, sheets.sheet, progressTicks()) { state, artwork, dragged, shown, _ ->
            musicUiState(state, artwork, dragged, shown, clock.elapsedNanos())
        }
            .onEach { next -> updateState { next } }
            .launchIn(viewModelScope)
        state.map { it.mode }.distinctUntilChanged().onEach(::collapseWhenStopped).launchIn(viewModelScope)
        val wanted = combine(player.state.map(::isPlaying), heroShown) { playing, shown -> playing && shown }
        wanted.onEach { if (!it) motion.reset() }.launchIn(viewModelScope)
        StationMotionFeed(motionClient).packets(wanted).onEach(motion::accept).launchIn(viewModelScope)
        player.refresh()
    }

    override fun handle(intent: MusicIntent) {
        when (intent) {
            MusicIntent.PlayPause -> send(PlayerCommand.PlayPause)
            MusicIntent.Next -> send(PlayerCommand.Next)
            MusicIntent.Previous -> send(PlayerCommand.Previous)
            MusicIntent.Retry -> player.refresh()
            MusicIntent.Expand -> sheets.show(PlayerSheet.EXPANDED)
            MusicIntent.Collapse -> sheets.show(PlayerSheet.COLLAPSED)
            is MusicIntent.HeroShown -> heroShown.value = intent.shown
            MusicIntent.SeekStarted -> drag.update { it.copy(seekMs = state.value.progress.positionMs) }
            is MusicIntent.SeekMoved -> drag.update { it.copy(seekMs = intent.positionMs) }
            is MusicIntent.SeekFinished -> finishSeek(intent.positionMs)
            MusicIntent.VolumeStarted -> drag.update { it.copy(volume = state.value.volume.level) }
            is MusicIntent.VolumeMoved -> drag.update { it.copy(volume = intent.level) }
            is MusicIntent.VolumeFinished -> finishVolume(intent.level)
        }
    }

    private fun collapseWhenStopped(mode: MusicMode) {
        if (mode != MusicMode.PLAYING) sheets.show(PlayerSheet.COLLAPSED)
    }

    private fun isPlaying(state: PlayerState): Boolean = state.active && state.player?.status == PlaybackStatus.PLAYING

    private fun progressTicks(): Flow<Unit> = player.state
        .map { it.player?.status == PlaybackStatus.PLAYING }
        .distinctUntilChanged()
        .flatMapLatest { playing -> if (playing) tickerFlow(PROGRESS_TICK) else flowOf(Unit) }
        .onStart { emit(Unit) }

    private fun finishSeek(positionMs: Long) {
        send(PlayerCommand.Seek(positionMs)) { drag.update { it.copy(seekMs = null) } }
    }

    private fun finishVolume(level: Int) {
        send(PlayerCommand.Volume(level)) { drag.update { it.copy(volume = null) } }
    }

    private fun send(command: PlayerCommand, afterDispatch: () -> Unit = {}) {
        viewModelScope.launch { player.send(command).failureOrNull()?.let { emit(MusicEvent.CommandFailed(it)) } }
        afterDispatch()
    }

    private companion object {
        val PROGRESS_TICK = 1.seconds
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(MusicViewModel::class)
@Inject
class MusicViewModelSource internal constructor(
    private val viewModel: () -> MusicViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
