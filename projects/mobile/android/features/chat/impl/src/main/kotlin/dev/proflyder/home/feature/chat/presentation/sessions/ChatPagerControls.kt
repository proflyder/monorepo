package dev.proflyder.home.feature.chat.presentation.sessions

import androidx.viewpager2.widget.ViewPager2
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatSessionsPagerBinding

internal class ChatPagerControls(
    private val binding: FragmentChatSessionsPagerBinding,
    private val dispatch: (ChatPagerIntent) -> Unit,
) {
    private val pageCallback = object : ViewPager2.OnPageChangeCallback() {
        override fun onPageSelected(position: Int) = dispatch(ChatPagerIntent.Select(position))
    }

    fun attach() = with(binding) {
        chatSessionsPager.registerOnPageChangeCallback(pageCallback)
        chatSessionsTabs.onSelectionRequested = { dispatch(ChatPagerIntent.Select(it)) }
        chatSessionsNew.setOnClickListener { dispatch(ChatPagerIntent.Create) }
    }

    fun renderCreating(creating: Boolean) {
        binding.chatSessionsNew.isEnabled = !creating
    }

    fun detach() = with(binding) {
        chatSessionsNew.setOnClickListener(null)
        chatSessionsTabs.onSelectionRequested = null
        chatSessionsPager.unregisterOnPageChangeCallback(pageCallback)
    }
}
