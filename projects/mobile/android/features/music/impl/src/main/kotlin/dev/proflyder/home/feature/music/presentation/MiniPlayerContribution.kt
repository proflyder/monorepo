package dev.proflyder.home.feature.music.presentation

import android.annotation.SuppressLint
import android.view.LayoutInflater
import android.view.ViewGroup
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.isVisible
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.proflyder.home.core.navigation.BottomSlotContribution
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.ui.ViewModelFactoryProvider
import dev.proflyder.home.feature.music.impl.R
import dev.proflyder.home.feature.music.impl.databinding.ViewMiniPlayerBinding
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.proflyder.home.feature.music.Artwork
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

@ContributesIntoSet(AppScope::class)
@Inject
class MiniPlayerContribution : BottomSlotContribution {
    override val order: Int = 0

    override fun attach(activity: AppCompatActivity, slot: ViewGroup, navigator: Navigator) {
        val binding = ViewMiniPlayerBinding.inflate(LayoutInflater.from(slot.context), slot, true)
        val factory = (activity.application as ViewModelFactoryProvider).viewModelFactory
        val viewModel = ViewModelProvider(activity, factory)[MiniPlayerViewModel::class.java]
        val binder = MiniPlayerBinder(binding).also { it.bind(viewModel::dispatch) }
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) { coroutineScope { observe(this, viewModel, binder, navigator) } }
        }
    }

    private fun observe(scope: CoroutineScope, viewModel: MiniPlayerViewModel, binder: MiniPlayerBinder, navigator: Navigator) {
        navigator.chrome.map { it.tabId }.distinctUntilChanged().onEach { tabShown(viewModel, it) }.launchIn(scope)
        viewModel.events.onEach { event -> onEvent(event, navigator) }.launchIn(scope)
        viewModel.state.map { it.copy(artwork = null) }.distinctUntilChanged().onEach(binder::render).launchIn(scope)
        viewModel.state.map { it.artwork }.distinctUntilChanged().onEach(binder::renderArtwork).launchIn(scope)
    }

    private fun tabShown(viewModel: MiniPlayerViewModel, tabId: String) = viewModel.dispatch(MiniPlayerIntent.TabShown(tabId))

    private fun onEvent(event: MiniPlayerEvent, navigator: Navigator) {
        when (event) {
            is MiniPlayerEvent.OpenTab -> navigator.selectTab(event.tabId)
        }
    }
}

internal class MiniPlayerBinder(private val binding: ViewMiniPlayerBinding) {
    @SuppressLint("ClickableViewAccessibility")
    fun bind(dispatch: (MiniPlayerIntent) -> Unit) {
        binding.root.setOnClickListener { dispatch(MiniPlayerIntent.Open) }
        binding.root.setOnTouchListener(SwipeUp(binding.root.context) { dispatch(MiniPlayerIntent.Open) })
        binding.miniPlayPause.setOnClickListener { dispatch(MiniPlayerIntent.PlayPause) }
        binding.miniNext.setOnClickListener { dispatch(MiniPlayerIntent.Next) }
    }

    fun render(state: MiniPlayerUiState) {
        binding.root.isVisible = state.visible
        binding.miniTitle.text = state.title
        binding.miniArtist.text = state.artist
        binding.miniArtist.isVisible = state.artist.isNotEmpty()
        binding.miniPlayPause.setIconResource(if (state.playing) R.drawable.music_ic_pause else R.drawable.music_ic_play)
        val description = if (state.playing) R.string.music_pause else R.string.music_play
        binding.miniPlayPause.contentDescription = binding.root.context.getString(description)
        binding.miniNext.isEnabled = state.canNext
    }

    fun renderArtwork(artwork: Artwork?) {
        binding.miniArtwork.showArtwork(artwork)
    }
}
