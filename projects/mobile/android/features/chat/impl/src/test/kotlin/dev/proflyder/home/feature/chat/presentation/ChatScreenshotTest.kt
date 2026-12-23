package dev.proflyder.home.feature.chat.presentation

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.widget.ImageView
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.feature.chat.data.LocalAttachment
import dev.proflyder.home.feature.chat.data.decodeThumbnail
import android.view.LayoutInflater
import android.view.View
import androidx.recyclerview.widget.LinearLayoutManager
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.theme.AppTheme
import dev.proflyder.home.core.ui.pinAboveKeyboard
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.data.ChatTimeline
import dev.proflyder.home.feature.chat.data.Outgoing
import dev.proflyder.home.feature.chat.impl.R
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding
import java.io.File
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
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
@Config(sdk = [35], qualifiers = "ru-w411dp-h891dp-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ChatScreenshotTest {
    private val streaming = ChatFixtures.message("m7", 7, ChatRole.ASSISTANT, "Перезапускаю `scheduler`", status = ChatStatus.STREAMING)
    private val queued = Outgoing("c9", "Спасибо!", ChatQuote("m4", ChatRole.ASSISTANT, "Всё в норме"), ChatFixtures.NOON + 900_000)

    private fun themed(theme: AppTheme): Context = ChatShots.themed(theme)

    private class LocalImages : ChatAdapterCallbacks() {
        override fun bindImage(media: BubbleMedia, target: ImageView) {
            media.path?.let { target.setImageBitmap(decodeThumbnail(File(it), PHOTO_WIDTH)) }
        }

        override fun bindWave(media: BubbleMedia, target: VoiceWaveView) {
            target.setLevels(FloatArray(VoiceWaveView.BARS) { 0.2f + 0.8f * kotlin.math.abs(kotlin.math.sin(it * 0.45f)) })
        }
    }

    private fun render(
        name: String,
        theme: AppTheme,
        timeline: ChatTimeline,
        playback: VoicePlayback? = null,
        prepare: (FragmentChatBinding) -> Unit = ::showReply,
        scrollUp: Int = 0,
    ): FragmentChatBinding {
        val context = themed(theme)
        val binding = FragmentChatBinding.inflate(LayoutInflater.from(context))
        val adapter = ChatAdapter(LocalImages())
        binding.chatList.layoutManager = LinearLayoutManager(context).apply { stackFromEnd = true }
        binding.chatList.adapter = adapter
        binding.root.setBackgroundColor(com.google.android.material.color.MaterialColors.getColor(binding.root, MaterialR.attr.colorSurface))
        adapter.submitList(ChatItems.build(timeline, ZoneOffset.ofHours(5), playback))
        prepare(binding)
        Robolectric.buildActivity(Activity::class.java).setup().get().setContentView(binding.root)
        binding.chatPanel.pinAboveKeyboard(binding.chatList)
        layout(binding.root)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        layout(binding.root)
        binding.chatList.scrollToPosition(adapter.itemCount - 1)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        binding.chatList.scrollBy(0, -scrollUp)
        shadowOf(android.os.Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(1))
        save(name, binding.root)
        return binding
    }

    private fun photo(): File {
        val bitmap = Bitmap.createBitmap(PHOTO_WIDTH, PHOTO_HEIGHT, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(Color.rgb(46, 125, 160))
        canvas.drawCircle(PHOTO_WIDTH * 0.7f, PHOTO_HEIGHT * 0.35f, PHOTO_HEIGHT * 0.2f, Paint().apply { color = Color.rgb(255, 213, 79) })
        val file = File.createTempFile("photo", ".jpg")
        file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, PNG_QUALITY, it) }
        return file
    }

    private fun media(): ChatTimeline {
        val image = photo()
        val outgoing = Outgoing(
            "c13",
            ChatFixtures.conversation[1].text,
            null,
            ChatFixtures.NOON + 13 * 60_000,
            attachments = listOf(LocalAttachment(image.path, ChatAttachmentKind.IMAGE, "image/jpeg", image.name, image.length())),
        )
        val answer = ChatFixtures.message("m11", 11, ChatRole.ASSISTANT, ChatFixtures.conversation[1].text)
        return ChatTimeline(
            messages = listOf(ChatFixtures.voice, answer, ChatFixtures.log),
            outbox = listOf(outgoing),
            loaded = true,
        )
    }

    @Test
    fun severalAttachmentsAreAllShown() {
        val photos = List(3) { photo() }
            .map { LocalAttachment(it.path, ChatAttachmentKind.IMAGE, "image/jpeg", it.name, it.length()) }
        val logs = listOf("kubelet.txt", "etcd.txt").map { LocalAttachment("/none/$it", ChatAttachmentKind.FILE, "text/plain", it, 2048) }
        val outgoing = Outgoing("c14", ChatFixtures.conversation[0].text, null, ChatFixtures.NOON, attachments = photos + logs)
        val timeline = ChatTimeline(messages = ChatFixtures.conversation.take(2), outbox = listOf(outgoing), loaded = true)
        val binding = render("chat-attachments-emerald", AppTheme.EMERALD, timeline, prepare = {})
        val bubble = binding.chatList.getChildAt(binding.chatList.childCount - 1)
        val images = bubble.findViewById<android.view.ViewGroup>(R.id.chat_images)
        assertEquals(listOf(2, 1), (0 until images.childCount).map { (images.getChildAt(it) as android.view.ViewGroup).childCount })
        assertEquals(2, bubble.findViewById<android.view.ViewGroup>(R.id.chat_files).childCount)
    }

    private fun recording(binding: FragmentChatBinding) {
        binding.chatRecording.visibility = View.VISIBLE
        binding.chatCompose.visibility = View.GONE
        binding.chatRecordingTime.text = android.text.format.DateUtils.formatElapsedTime(RECORDED_SECONDS)
    }

    private fun alerts(): ChatTimeline = ChatTimeline(
        messages = listOf(
            ChatFixtures.alert("m20", 20, "critical", resolved = false),
            ChatFixtures.alert("m21", 21, "warning", resolved = false),
            ChatFixtures.alert("m22", 22, "critical", resolved = true),
        ),
        loaded = true,
    )

    private fun digest(): ChatTimeline = ChatTimeline(
        messages = listOf(ChatFixtures.message("m30", 30, ChatRole.ASSISTANT, DIGEST_CARD)),
        loaded = true,
    )

    private var lastBinding: FragmentChatBinding? = null

    private fun cards(card: dev.proflyder.home.core.model.ChatCard): ChatTimeline = ChatTimeline(
        messages = listOf(ChatFixtures.card("m40", 40, card)),
        loaded = true,
    )

    private fun renderCard(name: String, card: dev.proflyder.home.core.model.ChatCard): List<com.google.android.material.button.MaterialButton> {
        val binding = render(name, AppTheme.EMERALD, cards(card), prepare = {})
        lastBinding = binding
        val group = binding.chatList.findViewById<android.view.ViewGroup>(R.id.chat_card_actions)
        assertEquals(card.title, binding.chatList.findViewById<android.widget.TextView>(R.id.chat_card_title).text.toString())
        return (0 until group.childCount).map { group.getChildAt(it) as com.google.android.material.button.MaterialButton }
    }

    @Test
    fun watchCardWithThreeActions() {
        val buttons = renderCard("chat-card-watch-emerald", ChatFixtures.watchCard)
        assertEquals(listOf("Черновик ответа", "Объяснить", "В трек"), buttons.map { it.text.toString() })
        assertTrue(buttons.all { it.isEnabled })
    }

    @Test
    fun replyCardShowsTheDraftAsAQuote() {
        val buttons = renderCard("chat-card-reply-emerald", ChatFixtures.replyCard)
        assertEquals(listOf("Отправить", "Изменить", "Не отвечать"), buttons.map { it.text.toString() })
    }

    @Test
    fun trackCardWithThreeButtons() {
        val buttons = renderCard("chat-card-track-emerald", ChatFixtures.trackCard)
        assertEquals(3, buttons.size)
    }

    @Test
    fun trackCardOffersTheTwoWorkerChoices() {
        val buttons = renderCard("chat-card-worker-choices-emerald", ChatFixtures.workerChoicesCard)
        assertEquals(listOf("Обновить", "Запустить", "С комментарием", "Отмена"), buttons.map { it.text.toString() })
    }

    @Test
    fun askingWorkerCardOffersAnswerAndStop() {
        val buttons = renderCard("chat-card-worker-asking-emerald", ChatFixtures.workerAskingCard)
        assertEquals(listOf("Обновить", "Ответить", "Остановить"), buttons.map { it.text.toString() })
    }

    @Test
    fun doneCardHidesItsButtonsAndShowsTheNote() {
        val buttons = renderCard("chat-card-done-emerald", ChatFixtures.doneCard)
        assertTrue(buttons.isEmpty())
        assertEquals(
            ChatFixtures.doneCard.stateNote,
            lastBinding?.chatList?.findViewById<android.widget.TextView>(R.id.chat_card_state)?.text?.toString(),
        )
    }

    @Test
    fun expiredCardHidesItsButtons() {
        val expired = ChatFixtures.replyCard.copy(state = dev.proflyder.home.core.model.ChatCardState.EXPIRED, stateNote = null)
        assertTrue(renderCard("chat-card-expired-emerald", expired).isEmpty())
    }

    private fun replyAfterSend(note: String, vararg ids: String) = ChatFixtures.replyCard.copy(
        actions = (ChatFixtures.replyCard.actions + dev.proflyder.home.core.model.ChatCardAction("to-track", "В трек"))
            .filter { it.id in ids },
        stateNote = note,
    )

    @Test
    fun sendingReplyHidesAllReplyButtonsAndKeepsOthers() {
        val buttons = renderCard("chat-card-sending-emerald", replyAfterSend("Отправка ответа…", "to-track"))
        assertEquals(listOf("В трек"), buttons.map { it.text.toString() })
    }

    @Test
    fun sentReplyShowsTheNoteWithoutReplyButtons() {
        val buttons = renderCard("chat-card-sent-emerald", replyAfterSend("Ответ отправлен", "to-track"))
        assertEquals(listOf("В трек"), buttons.map { it.text.toString() })
        assertEquals("Ответ отправлен", lastBinding?.chatList?.findViewById<android.widget.TextView>(R.id.chat_card_state)?.text?.toString())
    }

    @Test
    fun failedSendBringsBackSendAndEdit() {
        val card = replyAfterSend("Не удалось отправить: канал в архиве", "reply-send", "reply-edit", "to-track")
        val buttons = renderCard("chat-card-send-failed-emerald", card)
        assertEquals(listOf("Отправить", "Изменить", "В трек"), buttons.map { it.text.toString() })
        assertTrue(buttons.all { it.isEnabled })
    }

    @Test
    fun digestCardInEmerald() {
        val binding = render("chat-digest-card-emerald", AppTheme.EMERALD, digest(), prepare = {})
        val text = binding.chatList.findViewById<android.widget.TextView>(R.id.chat_text).text as android.text.Spanned
        assertEquals(DIGEST_RENDERED, text.toString())
        assertEquals(3, text.getSpans(0, text.length, android.text.style.URLSpan::class.java).size)
    }

    @Test
    fun alertsInEmerald() {
        val binding = render("chat-alerts-emerald", AppTheme.EMERALD, alerts(), prepare = {})
        assertEquals(4, binding.chatList.adapter?.itemCount)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun alertsInNeonDark() {
        render("chat-alerts-neon-dark", AppTheme.NEON, alerts(), prepare = {})
    }

    @Test
    fun mediaInEmerald() {
        val playback = VoicePlayback("a-f_v", 2_600, 7_400, playing = true)
        val binding = render("chat-media-emerald", AppTheme.EMERALD, media(), playback, prepare = {})
        assertEquals(5, binding.chatList.adapter?.itemCount)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun mediaInNeonDark() {
        render("chat-media-neon-dark", AppTheme.NEON, media(), prepare = ::recording)
    }

    private fun showReply(binding: FragmentChatBinding) {
        binding.chatReplyBar.visibility = View.VISIBLE
        binding.chatReplyAuthor.setText(chatAuthor(ChatRole.ASSISTANT))
        binding.chatReplyText.text = ChatFixtures.conversation[3].text.lines().first()
        binding.chatInput.setText(ChatFixtures.conversation[4].text)
        binding.chatSend.isEnabled = true
    }

    private fun layout(view: View) = ChatShots.layout(view)

    private fun save(name: String, view: View) = ChatShots.save(name, view)

    private fun conversation(): ChatTimeline =
        ChatTimeline(messages = ChatFixtures.conversation + streaming, outbox = listOf(queued), loaded = true)

    @Test
    fun conversationInEmerald() {
        val binding = render("chat-emerald", AppTheme.EMERALD, conversation())
        assertEquals(9, binding.chatList.adapter?.itemCount)
    }

    @Test
    fun conversationInNeon() {
        val binding = render("chat-neon", AppTheme.NEON, conversation())
        assertEquals(9, binding.chatList.adapter?.itemCount)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun conversationInEmeraldDark() {
        render("chat-emerald-dark", AppTheme.EMERALD, conversation())
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun conversationInNeonDark() {
        render("chat-neon-dark", AppTheme.NEON, conversation())
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun scrollFabFloatsAboveTheComposerWithoutABackgroundPlate() {
        val binding = render(
            "chat-fab-neon-dark",
            AppTheme.NEON,
            conversation(),
            prepare = { it.chatScrollDown.visibility = View.VISIBLE },
        )
        val gap = binding.root.resources.getDimensionPixelSize(R.dimen.chat_fab_gap)

        assertEquals(View.VISIBLE, binding.chatScrollDown.visibility)
        val buttonBottom = binding.chatScrollDown.bottom + binding.chatScrollDown.translationY
        assertEquals((binding.chatPanel.top + binding.chatComposeRow.top).toFloat(), buttonBottom + gap, 1f)
        assertTrue(binding.chatList.paddingBottom >= binding.chatPanel.height)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun typingInNeonDark() {
        val pending = ChatFixtures.message("m8", 8, ChatRole.ASSISTANT, "", status = ChatStatus.PENDING)
        val binding = render("chat-neon-typing", AppTheme.NEON, ChatTimeline(messages = ChatFixtures.conversation.take(1) + pending))
        assertEquals(ChatItem.Typing, (binding.chatList.adapter as ChatAdapter).currentList.last())
    }

    private fun interactive(name: String, timeline: ChatTimeline, prepare: (FragmentChatBinding) -> Unit): FragmentChatBinding =
        render(name, AppTheme.EMERALD, timeline, prepare = prepare)

    private fun header(header: dev.proflyder.home.core.model.ChatSessionHeader): (FragmentChatBinding) -> Unit = { binding ->
        binding.chatTitle.text = header.title
        ChatSessionBar(binding) {}.render(SessionToolbar(SessionHeaders.view(header, ChatFixtures.NOON, ZoneOffset.ofHours(5), requested = false), busy = false))
    }

    private val readingTimeline = ChatTimeline(
        messages = listOf(ChatFixtures.card("m41", 41, ChatFixtures.longTrackCard)),
        loaded = true,
    )

    private val longTimeline = ChatTimeline(
        messages = (1..3).map { ChatFixtures.card("m6$it", 60L + it, ChatFixtures.longTrackCard) },
        loaded = true,
    )

    private fun overlapped(name: String, prepare: (FragmentChatBinding) -> Unit): FragmentChatBinding {
        val context = themed(AppTheme.EMERALD)
        val scroll = (OVERLAP_DP * context.resources.displayMetrics.density).toInt()
        return render(name, AppTheme.EMERALD, longTimeline, prepare = prepare, scrollUp = scroll)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun darkPaletteCoversScrolledMessagesAndScrollsLongLists() {
        val binding = overlapped("chat_palette_open_dark") { binding ->
            binding.chatInput.setText(ChatFixtures.SLASH_DRAFT)
            ChatPaletteViews(binding) {}.render(ChatPalette.entries(ChatFixtures.SLASH_DRAFT, ChatFixtures.manyCommands))
        }
        val row = binding.root.resources.getDimensionPixelSize(R.dimen.chat_palette_row_height)
        assertTrue(binding.chatPalette.childCount >= 7)
        assertTrue(binding.chatPalettePanel.height < binding.chatPalette.height)
        assertTrue(binding.chatPalettePanel.height <= row * 5)
        assertEquals(255, binding.chatInputPill.background?.alpha)
        assertEquals(255, binding.chatTitlePill.background?.alpha)
        assertEquals(255, binding.chatSessionActionPill.background?.alpha)
    }

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun darkClosedPaletteKeepsGlassUntouched() {
        val binding = overlapped("chat_palette_closed_dark") { binding ->
            val palette = ChatPaletteViews(binding) {}
            palette.render(ChatPalette.entries(ChatFixtures.SLASH_DRAFT, ChatFixtures.manyCommands))
            palette.render(emptyList())
        }
        assertEquals(0, (binding.chatInputPill.background as android.graphics.drawable.ColorDrawable).color)
        assertEquals(0, (binding.chatTitlePill.background as android.graphics.drawable.ColorDrawable).color)
    }

    @Test
    fun paletteOpensAboveTheComposerAndFilters() {
        val binding = interactive("chat_palette_filtered", readingTimeline) { binding ->
            binding.chatInput.setText(ChatFixtures.RUN_DRAFT)
            ChatPaletteViews(binding) {}.render(ChatPalette.entries(ChatFixtures.RUN_DRAFT, ChatFixtures.commands, ChatFixtures.NOON, ZoneOffset.ofHours(5)))
        }
        assertEquals(View.VISIBLE, binding.chatPalette.visibility)
        assertEquals(2, binding.chatPalette.childCount)
        val open = interactive("chat_palette_open", readingTimeline) { binding ->
            binding.chatInput.setText(ChatFixtures.SLASH_DRAFT)
            ChatPaletteViews(binding) {}.render(ChatPalette.entries(ChatFixtures.SLASH_DRAFT, ChatFixtures.commands))
        }
        assertEquals(open.chatPanel.width, open.chatPalettePanel.width)
        assertEquals(open.chatPalettePanel.bottom + open.chatPanel.resources.getDimensionPixelSize(R.dimen.chat_floating_gap), open.chatComposeRow.top)
    }

    @Test
    fun watchToolbarIdleRunningFailed() = assertWatchToolbar(suffix = "")

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun watchToolbarIdleRunningFailedDark() = assertWatchToolbar(suffix = "_dark")

    private fun assertWatchToolbar(suffix: String) {
        val idle = interactive("chat_toolbar_watch_idle$suffix", readingTimeline, header(ChatFixtures.watchHeader()))
        assertEquals("следующий запуск сегодня в 06:07", idle.chatSessionStatus.text.toString())
        assertEquals(View.VISIBLE, idle.chatSessionActionPill.visibility)
        assertTrue(idle.chatSessionAction.isEnabled)
        assertEquals("Запустить сейчас", idle.chatSessionAction.contentDescription)
        assertEquals(idle.chatActionsPill.height, idle.chatSessionActionPill.height)
        val running = interactive("chat_toolbar_watch_running$suffix", readingTimeline, header(ChatFixtures.watchHeader(running = true)))
        assertEquals("выполняется · следующий запуск сегодня в 06:07", running.chatSessionStatus.text.toString())
        assertEquals(false, running.chatSessionAction.isEnabled)
        assertTrue(running.chatSessionAction.imageAlpha < 255)
        val failed = interactive("chat_toolbar_watch_failed$suffix", readingTimeline, header(ChatFixtures.watchHeader(error = "таймаут")))
        assertTrue(failed.chatSessionStatus.text.startsWith("ошибка: таймаут"))
        assertTrue(failed.chatSessionAction.isEnabled)
    }

    @Test
    fun tracksToolbarShowsCountsAndSync() = assertTracksToolbar(suffix = "")

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun tracksToolbarShowsCountsAndSyncDark() = assertTracksToolbar(suffix = "_dark")

    private fun assertTracksToolbar(suffix: String) {
        val binding = overlapped("chat_toolbar_tracks$suffix", header(ChatFixtures.tracksHeader))
        assertEquals("Мне 4 · Другим 8 · В работе 4", binding.chatSessionStatus.text.toString())
        assertEquals("Ждут меня 4 · Ждут других 8 · В работе 4", binding.chatSessionStatus.contentDescription)
        assertEquals(0, binding.chatSessionStatus.layout.getEllipsisCount(0))
        assertEquals(1, binding.chatSessionStatus.lineCount)
        assertEquals("Синхронизировать", binding.chatSessionAction.contentDescription)
        assertTrue(binding.chatSessionStatus.bottom <= binding.chatTitlePill.height)
    }

    @Test
    fun plainSessionToolbarHasNoStatusOrAction() = assertPlainToolbar(suffix = "")

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun plainSessionToolbarHasNoStatusOrActionDark() = assertPlainToolbar(suffix = "_dark")

    private fun assertPlainToolbar(suffix: String) {
        val binding = interactive("chat_toolbar_plain$suffix", readingTimeline) { binding ->
            binding.chatTitle.text = PLAIN_TITLE
            ChatSessionBar(binding) {}.render(SessionToolbar(null, busy = false))
        }
        assertEquals(View.GONE, binding.chatSessionStatus.visibility)
        assertEquals(View.GONE, binding.chatSessionActionPill.visibility)
    }

    @Test
    fun suggestionChipsSitUnderTheLastAssistantMessage() {
        val answer = ChatFixtures.message("m50", 50, ChatRole.ASSISTANT, "Наблюдение inbox: новых 2, ожидают 0.").copy(suggestions = ChatFixtures.suggestions)
        val timeline = ChatTimeline(messages = ChatFixtures.conversation.take(4) + answer, loaded = true)
        val binding = interactive("chat_suggestions", timeline) {}
        val adapter = binding.chatList.adapter as ChatAdapter
        assertTrue(adapter.currentList.last() is ChatItem.Suggestions)
    }

    private companion object {
        const val OVERLAP_DP = 180f
        const val PLAIN_TITLE = "Покупки"
        const val PNG_QUALITY = 100
        const val PHOTO_WIDTH = 640
        const val PHOTO_HEIGHT = 480
        const val RECORDED_SECONDS = 4L
        const val DIGEST_CARD = "**Релиз 4.12: сборка готова**\nНужно ревью\n\n" +
            "**Что изменилось**\n- Ночная сборка `release_4_12` зелёная\n- _Флейк_ в тесте `checkout_flow` ушёл\n\n" +
            "**Что сделать**\n- Посмотреть [PR 7](https://git.example.org/pr/7) до вечера\n\n" +
            "Ссылки: [ABC-42](https://tracker.example.org/ABC-42) · [PR 7](https://git.example.org/pr/7)"
        const val DIGEST_RENDERED = "Релиз 4.12: сборка готова\nНужно ревью\n\n" +
            "Что изменилось\n•  Ночная сборка release_4_12 зелёная\n•  Флейк в тесте checkout_flow ушёл\n\n" +
            "Что сделать\n•  Посмотреть PR 7 до вечера\n\n" +
            "Ссылки: ABC-42 · PR 7"
    }
}
