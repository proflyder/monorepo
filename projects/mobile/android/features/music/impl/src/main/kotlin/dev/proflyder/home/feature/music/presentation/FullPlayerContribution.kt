package dev.proflyder.home.feature.music.presentation

import android.view.LayoutInflater
import android.view.ViewGroup
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.proflyder.home.core.ui.NoticeKind
import dev.proflyder.home.core.ui.Notices
import dev.proflyder.home.core.navigation.OverlayContribution
import dev.proflyder.home.core.ui.ViewModelFactoryProvider
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerOverlayBinding
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch

@ContributesIntoSet(AppScope::class)
@Inject
class FullPlayerContribution : OverlayContribution {
    override val order: Int = 0

    override fun attach(activity: AppCompatActivity, overlay: ViewGroup) {
        val binding = ViewPlayerOverlayBinding.inflate(LayoutInflater.from(overlay.context), overlay, true)
        val factory = (activity.application as ViewModelFactoryProvider).viewModelFactory
        val viewModel = ViewModelProvider(activity, factory)[MusicViewModel::class.java]
        val view = FullPlayerView(binding).also { it.bind(viewModel::dispatch) }
        val back = CollapseOnBack { viewModel.dispatch(MusicIntent.Collapse) }
        activity.onBackPressedDispatcher.addCallback(activity, back)
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                coroutineScope { observe(this, viewModel, view, back, binding) }
            }
        }
    }

    private fun observe(
        scope: CoroutineScope,
        viewModel: MusicViewModel,
        view: FullPlayerView,
        back: OnBackPressedCallback,
        binding: ViewPlayerOverlayBinding,
    ) {
        val state = viewModel.state
        state.part(MusicUiState::track).onEach(view::renderTrack).launchIn(scope)
        state.part(MusicUiState::artwork).onEach(view::renderArtwork).launchIn(scope)
        state.part(MusicUiState::transport).onEach(view::renderTransport).launchIn(scope)
        state.part(MusicUiState::progress).onEach(view::renderProgress).launchIn(scope)
        state.part(MusicUiState::volume).onEach(view::renderVolume).launchIn(scope)
        state.part(::shownSheet).onEach(view.sheet::renderSheet).launchIn(scope)
        state.part { shownSheet(it) == PlayerSheet.EXPANDED }.onEach { back.isEnabled = it }.launchIn(scope)
        viewModel.events.onEach { event -> onEvent(event, binding) }.launchIn(scope)
    }

    private fun onEvent(event: MusicEvent, binding: ViewPlayerOverlayBinding) {
        when (event) {
            is MusicEvent.CommandFailed -> Notices.show(binding.root, event.failure.userMessage(binding.root.context), NoticeKind.Error, long = true)
        }
    }

    private fun <T> Flow<MusicUiState>.part(select: (MusicUiState) -> T): Flow<T> = map(select).distinctUntilChanged()
}

internal fun shownSheet(state: MusicUiState): PlayerSheet = if (state.mode == MusicMode.PLAYING) state.sheet else PlayerSheet.COLLAPSED

internal class CollapseOnBack(private val collapse: () -> Unit) : OnBackPressedCallback(false) {
    override fun handleOnBackPressed() = collapse()
}
