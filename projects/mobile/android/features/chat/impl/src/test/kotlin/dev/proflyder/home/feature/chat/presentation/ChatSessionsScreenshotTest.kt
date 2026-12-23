package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import android.app.Activity
import android.view.LayoutInflater
import android.view.View
import androidx.recyclerview.widget.ConcatAdapter
import androidx.recyclerview.widget.LinearLayoutManager
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.designsystem.glass.bindGlassBackdrop
import dev.proflyder.home.core.designsystem.list.ListHeaderSpacer
import dev.proflyder.home.core.model.ChatSession
import dev.proflyder.home.core.navigation.ToolbarSlots
import dev.proflyder.home.feature.chat.impl.databinding.ChatToolbarSearchButtonBinding
import dev.proflyder.home.feature.chat.impl.databinding.ChatToolbarSearchFieldBinding
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatSessionsPagerBinding
import dev.proflyder.home.feature.chat.presentation.search.ToolbarSearchLook
import dev.proflyder.home.feature.chat.presentation.search.ToolbarSearchView
import android.content.Context
import android.view.Gravity
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.widget.Toolbar
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.appbar.MaterialToolbar
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.theme.AppTheme
import dev.proflyder.home.core.ui.ContentInsets
import dev.proflyder.home.core.ui.applyContentInsets
import dev.proflyder.home.core.ui.pinAboveKeyboard
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.PreviewFixtures
import dev.proflyder.home.feature.chat.data.ChatTimeline
import dev.proflyder.home.feature.chat.impl.R
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatSessionsBinding
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsAdapter
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsUiState
import dev.proflyder.home.feature.chat.presentation.sessions.SessionRow
import dev.proflyder.home.feature.chat.presentation.sessions.SessionRowListener
import dev.proflyder.home.feature.chat.presentation.sessions.SessionRows
import java.time.ZoneOffset
import dev.proflyder.home.feature.chat.data.FakeChatClient
import dev.proflyder.home.feature.chat.data.everywhere
import dev.proflyder.home.feature.chat.data.LiveChatSessionsRepository
import dev.proflyder.home.feature.chat.presentation.sessions.ChatPagerControls
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsPagerViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.map
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import com.google.android.material.R as MaterialR

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = LIGHT)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ChatSessionsScreenshotTest {
    private object NoRows : SessionRowListener {
        override fun onOpen(row: SessionRow.Item) = Unit

        override fun onActions(row: SessionRow.Item, anchor: View) = Unit

        override fun onArchive() = Unit
    }

    private fun pageView(
        context: Context,
        parent: ViewGroup?,
        sessions: List<ChatSession>,
        query: String = "",
        listener: SessionRowListener = NoRows,
    ): FragmentChatSessionsBinding {
        val binding = FragmentChatSessionsBinding.inflate(LayoutInflater.from(context), parent, false)
        val adapter = ChatSessionsAdapter(listener)
        val list = binding.chatSessionsList
        list.adapter = ConcatAdapter(ListHeaderSpacer.leading(list, binding.chatSessionsHeader), adapter)
        list.addFullWidthRows(list.resources.getDimensionPixelSize(R.dimen.chat_session_divider_inset))
        val state = ChatSessionsUiState(
            sessions = sessions.filterNot { it.archived },
            archivedCount = sessions.count { it.archived },
            loaded = true,
            query = query,
        )
        adapter.submitList(SessionRows.build(state))
        list.applyContentInsets()
        return binding
    }

    private fun show(name: String, root: View) {
        root.setBackgroundColor(MaterialColors.getColor(root, android.R.attr.colorBackground))
        Robolectric.buildActivity(Activity::class.java).setup().get().setContentView(root)
        ChatShots.applyInsets(root, keyboard = 0, statusBar = 0)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        ChatShots.save(name, root)
    }

    private fun sessionList(name: String): FragmentChatSessionsBinding {
        val binding = pageView(ChatShots.themed(AppTheme.EMERALD), null, ChatFixtures.sessions)
        show(name, binding.root)
        return binding
    }

    @Test
    fun sessionListLight() {
        val binding = sessionList("chat-sessions-light")
        val active = ChatFixtures.sessions.count { !it.archived }
        assertEquals(HEADER_AND_ARCHIVE + active, binding.chatSessionsList.adapter?.itemCount)
    }

    @Test
    fun markdownPreviewsArePlain() {
        val context = ChatShots.themed(AppTheme.EMERALD)
        val binding = pageView(context, null, PreviewFixtures.markdownSessions)
        show("chat-sessions-markdown-preview-light", binding.root)
        val list = binding.chatSessionsList
        val shown = (HEADER_ONLY until HEADER_ONLY + PreviewFixtures.markdownSessions.size).map { position ->
            list.findViewHolderForAdapterPosition(position)?.itemView?.findViewById<TextView>(R.id.chat_session_preview)?.text.toString()
        }
        val expected = listOf(
            PreviewFixtures.cases[0].plain,
            context.getString(R.string.chat_session_preview_me, PreviewFixtures.cases[3].plain),
            PreviewFixtures.cases[4].plain,
        )
        assertEquals(expected, shown)
    }

    @Test
    @Config(qualifiers = DARK)
    fun sessionListDark() {
        sessionList("chat-sessions-dark")
    }

    private fun searchOpen(name: String): ChatToolbarSearchFieldBinding {
        val context = ChatShots.themed(AppTheme.EMERALD)
        val column = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        val toolbar = MaterialToolbar(context)
        val row = LinearLayout(context).apply { gravity = Gravity.CENTER_VERTICAL }
        val title = TextView(context)
        val field = ChatToolbarSearchFieldBinding.inflate(LayoutInflater.from(context), row, false)
        row.addView(title)
        row.addView(field.root)
        toolbar.addView(row, Toolbar.LayoutParams(Toolbar.LayoutParams.WRAP_CONTENT, Toolbar.LayoutParams.MATCH_PARENT))
        val end = LinearLayout(context)
        toolbar.addView(end, Toolbar.LayoutParams(Toolbar.LayoutParams.WRAP_CONTENT, Toolbar.LayoutParams.WRAP_CONTENT, Gravity.END))
        val slots = ToolbarSlots(row, end, column, title)
        val button = ChatToolbarSearchButtonBinding.inflate(LayoutInflater.from(context), end, false)
        end.addView(button.root)
        ToolbarSearchView(slots, button, field).render(ToolbarSearchLook(available = true, open = true, query = QUERY))
        field.chatToolbarSearchInput.setText(QUERY)
        column.addView(toolbar, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, ChatShots.dp(column, TOOLBAR_DP)))
        val page = pageView(context, column, ChatFixtures.sessions, QUERY)
        column.addView(page.root, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        show(name, column)
        assertEquals(View.GONE, title.visibility)
        assertEquals(View.GONE, button.root.visibility)
        assertEquals(View.VISIBLE, field.root.visibility)
        assertEquals(HEADER_ONLY + 1, page.chatSessionsList.adapter?.itemCount)
        return field
    }

    private fun speakerList(name: String) {
        var actions = 0
        val listener = object : SessionRowListener by NoRows {
            override fun onActions(row: SessionRow.Item, anchor: View) {
                actions += 1
            }
        }
        val sessions = listOf(ChatFixtures.speaker) + ChatFixtures.sessions
        val binding = pageView(ChatShots.themed(AppTheme.EMERALD), null, sessions, listener = listener)
        show(name, binding.root)
        val list = binding.chatSessionsList
        val speakerRow = list.findViewHolderForAdapterPosition(HEADER_ONLY)?.itemView
        val otherRow = list.findViewHolderForAdapterPosition(HEADER_AND_ARCHIVE + 1)?.itemView
        assertTrue(list.findViewHolderForAdapterPosition(HEADER_AND_ARCHIVE)?.itemView?.isClickable == true)
        speakerRow?.performLongClick()
        assertEquals(0, actions)
        otherRow?.performLongClick()
        assertEquals(1, actions)
    }

    private fun systemList(name: String) {
        var actions = 0
        val listener = object : SessionRowListener by NoRows {
            override fun onActions(row: SessionRow.Item, anchor: View) {
                actions += 1
            }
        }
        val sessions = listOf(ChatFixtures.speaker, ChatFixtures.alerts) + ChatFixtures.sessions
        val binding = pageView(ChatShots.themed(AppTheme.EMERALD), null, sessions, listener = listener)
        show(name, binding.root)
        val list = binding.chatSessionsList
        val alertsRow = list.findViewHolderForAdapterPosition(HEADER_ONLY + 1)?.itemView
        val otherRow = list.findViewHolderForAdapterPosition(HEADER_AND_ARCHIVE + 2)?.itemView
        assertTrue(list.findViewHolderForAdapterPosition(HEADER_AND_ARCHIVE + 1)?.itemView?.isClickable == true)
        alertsRow?.performLongClick()
        assertEquals(0, actions)
        otherRow?.performLongClick()
        assertEquals(1, actions)
    }

    @Test
    fun alertsPinnedUnderSpeakerLight() = systemList("chat-sessions-alerts-light")

    @Test
    @Config(qualifiers = DARK)
    fun alertsPinnedUnderSpeakerDark() = systemList("chat-sessions-alerts-dark")

    @Test
    fun speakerPinnedFirstLight() = speakerList("chat-sessions-speaker-light")

    @Test
    @Config(qualifiers = DARK)
    fun speakerPinnedFirstDark() = speakerList("chat-sessions-speaker-dark")

    @Test
    fun searchOpenLight() {
        searchOpen("chat-sessions-search-light")
    }

    @Test
    @Config(qualifiers = DARK)
    fun searchOpenDark() {
        searchOpen("chat-sessions-search-dark")
    }

    private fun assistantTabs(name: String, selected: Int): FragmentChatSessionsPagerBinding {
        val context = ChatShots.themed(AppTheme.EMERALD)
        val binding = FragmentChatSessionsPagerBinding.inflate(LayoutInflater.from(context))
        val lists = listOf(ChatFixtures.sessions, ChatFixtures.sessions.filterNot { it.archived }.takeLast(2))
        binding.chatSessionsPager.adapter = ShotPages(lists)
        binding.chatSessionsPager.setCurrentItem(selected, false)
        binding.chatSessionsHeader.visibility = View.VISIBLE
        binding.chatSessionsTabs.setLabels(ChatFixtures.assistants.instances.map { it.title })
        binding.chatSessionsTabs.select(selected)
        show(name, binding.root)
        return binding
    }

    private fun assertTabs(binding: FragmentChatSessionsPagerBinding, selected: Int) {
        assertEquals(View.VISIBLE, binding.chatSessionsHeader.visibility)
        assertEquals(2, binding.chatSessionsTabs.childCount)
        assertEquals(selected, binding.chatSessionsTabs.selectedIndex)
        assertEquals(selected, binding.chatSessionsPager.currentItem)
    }

    @Test
    fun personalTabLight() = assertTabs(assistantTabs("chat-sessions-tab-personal-light", 0), 0)

    @Test
    @Config(qualifiers = DARK)
    fun personalTabDark() = assertTabs(assistantTabs("chat-sessions-tab-personal-dark", 0), 0)

    @Test
    fun workTabLight() = assertTabs(assistantTabs("chat-sessions-tab-work-light", 1), 1)

    @Test
    @Config(qualifiers = DARK)
    fun workTabDark() = assertTabs(assistantTabs("chat-sessions-tab-work-dark", 1), 1)

    private fun sharedFab(name: String) {
        val client = FakeChatClient().apply { sessions = ChatFixtures.sessions.toMutableList() }
        val switch = FakeAssistantSwitch().apply { choice.value = ChatFixtures.assistants }
        client.currentInstance = { switch.choice.value.selectedId }
        val scope = CoroutineScope(Dispatchers.Main)
        val repository = LiveChatSessionsRepository(client.everywhere(), scope, switch.choice.map { it.selectedId }, currentInstance = { switch.choice.value.selectedId })
        val model = ChatSessionsPagerViewModel(switch, repository)
        val binding = assistantTabs(name, 0)
        val fab = binding.chatSessionsNew
        ChatPagerControls(binding, model::dispatch).attach()
        binding.chatSessionsPager.setCurrentItem(1, false)
        binding.chatSessionsTabs.select(model.state.value.selectedIndex)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        ChatShots.save(name, binding.root)
        assertSame(fab, binding.chatSessionsNew)
        assertSame(binding.root, fab.parent)
        assertEquals(View.VISIBLE, fab.visibility)
        assertEquals("work", switch.choice.value.selectedId)
        fab.performClick()
        shadowOf(android.os.Looper.getMainLooper()).idle()
        assertEquals(listOf<String?>("work"), client.createdIn)
        scope.cancel()
    }

    @Test
    fun sharedFabLight() = sharedFab("chat-sessions-fab-work-light")

    @Test
    @Config(qualifiers = DARK)
    fun sharedFabDark() = sharedFab("chat-sessions-fab-work-dark")

    private inner class ShotPages(private val lists: List<List<ChatSession>>) : RecyclerView.Adapter<ShotPage>() {
        override fun getItemCount(): Int = lists.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): ShotPage =
            ShotPage(pageView(parent.context, parent, lists[viewType]))

        override fun getItemViewType(position: Int): Int = position

        override fun onBindViewHolder(holder: ShotPage, position: Int) = Unit
    }

    private class ShotPage(binding: FragmentChatSessionsBinding) : RecyclerView.ViewHolder(binding.root) {
        init {
            binding.root.layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        }
    }

    private val timeline = ChatTimeline(
        messages = ChatFixtures.conversation + ChatFixtures.message(
            "m7",
            7,
            ChatRole.ASSISTANT,
            "Смотрю логи `scheduler`: под перезапускался из-за OOMKilled.",
            status = ChatStatus.STREAMING,
        ),
        loaded = true,
        tools = mapOf("m7" to "kubernetes_logs"),
    )

    private fun conversation(name: String, keyboard: Boolean): FragmentChatBinding =
        conversation(name, keyboard, timeline, ChatFixtures.sessions[2].title.orEmpty())

    private fun conversation(name: String, keyboard: Boolean, shown: ChatTimeline, title: String): FragmentChatBinding {
        val context = ChatShots.themed(AppTheme.EMERALD)
        val binding = FragmentChatBinding.inflate(LayoutInflater.from(context))
        val adapter = ChatAdapter(ChatAdapterCallbacks())
        binding.chatList.layoutManager = LinearLayoutManager(context).apply { stackFromEnd = true }
        binding.chatList.adapter = adapter
        binding.root.setBackgroundColor(MaterialColors.getColor(binding.root, android.R.attr.colorBackground))
        adapter.submitList(ChatItems.build(shown, ZoneOffset.ofHours(5)))
        binding.chatTitle.text = title
        shown.activeTool?.let { binding.chatSubtitle.text = context.getString(R.string.chat_tool_running, it) }
        binding.chatSubtitle.visibility = if (shown.activeTool == null) View.GONE else View.VISIBLE
        binding.chatStop.visibility = if (shown.activeTool == null) View.GONE else View.VISIBLE
        binding.chatMic.visibility = if (shown.activeTool == null) View.VISIBLE else View.GONE
        Robolectric.buildActivity(Activity::class.java).setup().get().setContentView(binding.root)
        binding.chatList.applyContentInsets(ContentInsets(bottom = false))
        binding.chatPanel.pinAboveKeyboard(binding.chatList)
        binding.chatHeader.bindGlassBackdrop(binding.chatList)
        binding.chatPanel.bindGlassBackdrop(binding.chatList)
        if (keyboard) typeDraft(binding)
        val keys = if (keyboard) ChatShots.dp(binding.root, ChatShots.KEYBOARD_DP) else 0
        ChatShots.applyInsets(binding.root, keys)
        binding.chatList.scrollToPosition(adapter.itemCount - 1)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        val keyColor = MaterialColors.getColor(binding.root, MaterialR.attr.colorSurfaceContainerHighest)
        ChatShots.save(name, binding.root, keys, keyColor)
        assertScrims(binding)
        return binding
    }

    private fun typeDraft(binding: FragmentChatBinding) {
        binding.chatReplyBar.visibility = View.VISIBLE
        binding.chatExtras.visibility = View.VISIBLE
        val quote = ChatQuote("m4", ChatRole.ASSISTANT, ChatFixtures.conversation[3].text)
        binding.chatReplyAuthor.setText(chatAuthor(quote.role))
        binding.chatReplyText.text = quote.text.lines().first()
        binding.chatInput.setText(ChatFixtures.DRAFT)
        binding.chatInput.requestFocus()
        binding.chatSend.visibility = View.VISIBLE
        binding.chatStop.visibility = View.GONE
    }

    private fun assertFloating(binding: FragmentChatBinding, keyboard: Int) {
        val root = binding.root
        val status = ChatShots.dp(root, ChatShots.STATUS_BAR_DP)
        val bottom = maxOf(keyboard, ChatShots.dp(root, ChatShots.NAV_BAR_DP))
        assertTrue("header clears the status bar", binding.chatHeader.paddingTop >= status)
        assertEquals("panel sits on the keyboard", root.height - bottom, binding.chatPanel.bottom)
        assertTrue("messages scroll under the header", binding.chatList.top == 0 && binding.chatList.paddingTop >= binding.chatHeader.height)
        assertTrue("messages scroll under the input", binding.chatList.paddingBottom >= binding.chatPanel.height)
    }

    private fun assertScrims(binding: FragmentChatBinding) {
        val root = binding.root
        val shot = android.graphics.Bitmap.createBitmap(root.width, root.height, android.graphics.Bitmap.Config.ARGB_8888)
        root.draw(android.graphics.Canvas(shot))
        val background = MaterialColors.getColor(root, android.R.attr.colorBackground)
        assertEquals("status bar scrim is opaque", background, shot.getPixel(1, 1))
        assertEquals("navigation scrim is opaque", background, shot.getPixel(1, root.height - 2))
    }

    private val speakerTimeline = ChatTimeline(messages = ChatFixtures.speakerConversation, loaded = true)

    @Test
    fun speakerConversationLight() =
        assertFloating(conversation("chat-speaker-conversation-light", false, speakerTimeline, ChatFixtures.speaker.title.orEmpty()), 0)

    @Test
    @Config(qualifiers = DARK)
    fun speakerConversationDark() =
        assertFloating(conversation("chat-speaker-conversation-dark", false, speakerTimeline, ChatFixtures.speaker.title.orEmpty()), 0)

    @Test
    fun conversationLight() = assertFloating(conversation("chat-conversation-light", keyboard = false), 0)

    @Test
    @Config(qualifiers = DARK)
    fun conversationDark() = assertFloating(conversation("chat-conversation-dark", keyboard = false), 0)

    @Test
    fun conversationKeyboardLight() {
        val binding = conversation("chat-conversation-keyboard-light", keyboard = true)
        assertFloating(binding, ChatShots.dp(binding.root, ChatShots.KEYBOARD_DP))
        assertTrue("the input grows to two lines", binding.chatInput.lineCount >= 2)
    }

    @Test
    @Config(qualifiers = DARK)
    fun conversationKeyboardDark() {
        val binding = conversation("chat-conversation-keyboard-dark", keyboard = true)
        assertFloating(binding, ChatShots.dp(binding.root, ChatShots.KEYBOARD_DP))
    }
}

private const val HEADER_AND_ARCHIVE = 2
private const val HEADER_ONLY = 1
private const val TOOLBAR_DP = 64
private const val QUERY = "гор"
private const val LIGHT = "ru-w411dp-h891dp-xxhdpi"
private const val DARK = "ru-w411dp-h891dp-night-xxhdpi"
