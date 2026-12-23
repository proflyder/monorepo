package dev.proflyder.home.feature.chat.presentation.sessions

import android.os.Bundle
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.DiffUtil
import androidx.viewpager2.adapter.FragmentStateAdapter
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.chat.ChatConversationDestination
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatSessionsPagerBinding
import dev.proflyder.home.feature.chat.presentation.search.ownToolbarSearch

internal class ChatSessionsPagerFragment :
    ScreenFragment<FragmentChatSessionsPagerBinding, ChatPagerUiState, ChatPagerIntent, ChatSessionsEvent>(
        FragmentChatSessionsPagerBinding::inflate,
    ) {
    override val viewModel: ChatSessionsPagerViewModel by screenViewModel()

    private var controls: ChatPagerControls? = null

    override fun onViewReady(binding: FragmentChatSessionsPagerBinding, savedInstanceState: Bundle?) {
        ownToolbarSearch()
        val pages = ChatSessionsPages(this)
        binding.chatSessionsPager.adapter = pages
        val pagerControls = ChatPagerControls(binding, ::dispatch).also { controls = it }
        pagerControls.attach()
        render(ChatPagerUiState::creating, pagerControls::renderCreating)
        render(ChatPagerUiState::pages) { pages.submit(it) }
        render(ChatPagerUiState::tabs, ::renderTabs)
        render(ChatPagerUiState::selectedIndex, ::renderSelection)
    }

    private fun renderTabs(tabs: List<String>) = with(binding) {
        chatSessionsHeader.setVisible(tabs.isNotEmpty())
        chatSessionsTabs.setLabels(tabs)
        chatSessionsTabs.select(viewModel.state.value.selectedIndex)
    }

    private fun renderSelection(index: Int) = with(binding) {
        if (chatSessionsPager.currentItem != index) chatSessionsPager.setCurrentItem(index, isResumed && chatSessionsPager.isLaidOut)
        if (chatSessionsTabs.selectedIndex != index) chatSessionsTabs.select(index)
    }

    override fun onEvent(event: ChatSessionsEvent) {
        when (event) {
            is ChatSessionsEvent.Open -> navigate(Route.Screen(ChatConversationDestination(event.sessionId, viewModel.state.value.choice.selectedId)))
            is ChatSessionsEvent.Failure -> showFailure(event.failure)
        }
    }

    override fun onBindingDestroyed() {
        controls?.detach()
        controls = null
        binding.chatSessionsPager.adapter = null
    }
}

internal class ChatSessionsPages(host: Fragment) : FragmentStateAdapter(host) {
    private var pages: List<String?> = emptyList()

    fun submit(next: List<String?>) {
        if (next == pages) return
        val diff = DiffUtil.calculateDiff(PageDiff(pages, next))
        pages = next
        diff.dispatchUpdatesTo(this)
    }

    override fun getItemCount(): Int = pages.size

    override fun getItemId(position: Int): Long = idOf(pages[position])

    override fun containsItem(itemId: Long): Boolean = pages.any { idOf(it) == itemId }

    override fun createFragment(position: Int): Fragment =
        ChatSessionsFragment().apply { arguments = Bundle().apply { putString(KEY_INSTANCE, pages[position]) } }

    private fun idOf(instance: String?): Long = instance?.hashCode()?.toLong() ?: NO_INSTANCE_ID

    companion object {
        const val KEY_INSTANCE = "chat.sessions.instance"
        private const val NO_INSTANCE_ID = Long.MIN_VALUE
    }
}

private class PageDiff(private val old: List<String?>, private val new: List<String?>) : DiffUtil.Callback() {
    override fun getOldListSize(): Int = old.size

    override fun getNewListSize(): Int = new.size

    override fun areItemsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean = old[oldItemPosition] == new[newItemPosition]

    override fun areContentsTheSame(oldItemPosition: Int, newItemPosition: Int): Boolean = areItemsTheSame(oldItemPosition, newItemPosition)
}
