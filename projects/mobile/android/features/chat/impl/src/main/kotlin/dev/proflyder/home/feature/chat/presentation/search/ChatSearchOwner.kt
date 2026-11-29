package dev.proflyder.home.feature.chat.presentation.search

import androidx.activity.OnBackPressedCallback
import androidx.fragment.app.Fragment
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.chat.ChatGraph
import kotlinx.coroutines.launch

internal fun Fragment.ownToolbarSearch(search: ChatSearch = requireContext().appGraph<ChatGraph>().chatComponents.search) {
    val owner = viewLifecycleOwner
    val back = SearchBack(search)
    requireActivity().onBackPressedDispatcher.addCallback(owner, back)
    owner.lifecycle.addObserver(SearchOwnership(search))
    owner.lifecycleScope.launch {
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) { search.state.collect { back.isEnabled = it.open } }
    }
}

internal class SearchBack(private val search: ChatSearch) : OnBackPressedCallback(false) {
    override fun handleOnBackPressed() = search.close()
}

private class SearchOwnership(private val search: ChatSearch) : DefaultLifecycleObserver {
    override fun onStart(owner: LifecycleOwner) = search.attachOwner()

    override fun onStop(owner: LifecycleOwner) = search.detachOwner()
}
