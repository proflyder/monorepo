package dev.proflyder.home.feature.music.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.music.data.Cover
import dev.proflyder.home.feature.music.data.Covers
import dev.proflyder.home.feature.music.MusicFeatureEntry
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch

internal data class MiniPlayerUiState(
    val visible: Boolean = false,
    val title: String = "",
    val artist: String = "",
    val playing: Boolean = false,
    val canNext: Boolean = false,
    val cover: Cover? = null,
)

internal sealed interface MiniPlayerIntent {
    data class TabShown(val tabId: String) : MiniPlayerIntent
    data object Open : MiniPlayerIntent
    data object PlayPause : MiniPlayerIntent
    data object Next : MiniPlayerIntent
}

internal sealed interface MiniPlayerEvent {
    data class CommandFailed(val failure: RemoteFailure) : MiniPlayerEvent
}

@Inject
internal class MiniPlayerViewModel(
    private val player: MusicPlayer,
    covers: Covers,
    private val sheets: PlayerSheetState,
) : StateViewModel<MiniPlayerUiState, MiniPlayerIntent, MiniPlayerEvent>(MiniPlayerUiState()) {
    private val tab = MutableStateFlow("")

    init {
        combine(player.state, covers.current, tab, sheets.sheet, ::miniPlayerUiState)
            .onEach { next -> updateState { next } }
            .launchIn(viewModelScope)
    }

    override fun handle(intent: MiniPlayerIntent) {
        when (intent) {
            is MiniPlayerIntent.TabShown -> tab.value = intent.tabId
            MiniPlayerIntent.Open -> sheets.show(PlayerSheet.EXPANDED)
            MiniPlayerIntent.PlayPause -> send(PlayerCommand.PlayPause)
            MiniPlayerIntent.Next -> send(PlayerCommand.Next)
        }
    }

    private fun send(command: PlayerCommand) {
        viewModelScope.launch { player.send(command).failureOrNull()?.let { emit(MiniPlayerEvent.CommandFailed(it)) } }
    }
}

internal fun miniPlayerUiState(
    state: PlayerState,
    cover: Cover?,
    tabId: String,
    sheet: PlayerSheet = PlayerSheet.COLLAPSED,
): MiniPlayerUiState {
    val player = state.player?.takeIf { state.active } ?: return MiniPlayerUiState()
    return MiniPlayerUiState(
        visible = tabId != MusicFeatureEntry.ID || sheet == PlayerSheet.COLLAPSED,
        title = player.title,
        artist = player.artist.ifEmpty { player.album },
        playing = player.status == PlaybackStatus.PLAYING,
        canNext = PlayerAction.NEXT in player.actions,
        cover = cover?.takeIf { it.version == player.artwork },
    )
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(MiniPlayerViewModel::class)
@Inject
class MiniPlayerViewModelSource internal constructor(
    private val viewModel: () -> MiniPlayerViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
