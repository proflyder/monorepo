package dev.proflyder.home.feature.chat.presentation.sessions

import android.os.Bundle
import androidx.fragment.app.Fragment
import androidx.viewpager2.adapter.FragmentStateAdapter
import androidx.viewpager2.widget.ViewPager2
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatSessionsPagerBinding
import dev.proflyder.home.feature.chat.presentation.search.ownToolbarSearch

internal class ChatSessionsPagerFragment :
    ScreenFragment<FragmentChatSessionsPagerBinding, ChatPagerUiState, ChatPagerIntent, Nothing>(
        FragmentChatSessionsPagerBinding::inflate,
    ) {
    override val viewModel: ChatSessionsPagerViewModel by screenViewModel()

    private val pageCallback = object : ViewPager2.OnPageChangeCallback() {
        override fun onPageSelected(position: Int) = dispatch(ChatPagerIntent.Select(position))
    }

    override fun onViewReady(binding: FragmentChatSessionsPagerBinding, savedInstanceState: Bundle?) {
        ownToolbarSearch()
        val pages = ChatSessionsPages(this)
        binding.chatSessionsPager.adapter = pages
        binding.chatSessionsPager.registerOnPageChangeCallback(pageCallback)
        binding.chatSessionsTabs.onSelectionRequested = { dispatch(ChatPagerIntent.Select(it)) }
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

    override fun onBindingDestroyed() {
        binding.chatSessionsTabs.onSelectionRequested = null
        binding.chatSessionsPager.unregisterOnPageChangeCallback(pageCallback)
        binding.chatSessionsPager.adapter = null
    }
}

internal class ChatSessionsPages(host: Fragment) : FragmentStateAdapter(host) {
    private var pages: List<String?> = emptyList()

    fun submit(next: List<String?>) {
        if (next == pages) return
        pages = next
        notifyDataSetChanged()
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
