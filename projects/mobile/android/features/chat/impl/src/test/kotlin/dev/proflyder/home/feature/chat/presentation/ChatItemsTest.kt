package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.ChatFocus
import dev.proflyder.home.feature.chat.ChatLink
import dev.proflyder.home.feature.chat.ChatRoute
import dev.proflyder.home.feature.chat.data.ChatTimeline
import dev.proflyder.home.feature.chat.data.Outgoing
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatItemsTest {
    private val zone = ZoneOffset.ofHours(5)

    @Test
    fun aConversationGetsOneDayHeaderAndBubblesInOrder() {
        val items = ChatItems.build(ChatTimeline(messages = ChatFixtures.conversation), zone)
        assertTrue(items.first() is ChatItem.Day)
        val bubbles = items.filterIsInstance<ChatItem.Bubble>()
        assertEquals(6, bubbles.size)
        assertEquals(listOf(true, false, true, false, true, false), bubbles.map { it.mine })
        assertEquals(BubbleState.FAILED, bubbles.last().state)
        assertEquals("m2", bubbles[2].quote?.id)
    }

    @Test
    fun suggestionsShowOnlyUnderTheLastSettledAssistantMessage() {
        val offered = ChatFixtures.message("m30", 30, ChatRole.ASSISTANT, "Готово").copy(suggestions = ChatFixtures.suggestions)
        val last = ChatItems.build(ChatTimeline(messages = ChatFixtures.conversation.dropLast(1) + offered), zone)
        assertEquals(ChatItem.Suggestions("m30", ChatFixtures.suggestions), last.last())
        val answered = ChatFixtures.message("m31", 31, ChatRole.USER, "Ещё")
        assertTrue(ChatItems.build(ChatTimeline(messages = listOf(offered, answered)), zone).none { it is ChatItem.Suggestions })
        val queued = Outgoing("c1", "Ещё", null, ChatFixtures.NOON)
        assertTrue(ChatItems.build(ChatTimeline(messages = listOf(offered), outbox = listOf(queued)), zone).none { it is ChatItem.Suggestions })
        val streaming = offered.copy(status = ChatStatus.STREAMING)
        assertTrue(ChatItems.build(ChatTimeline(messages = listOf(streaming)), zone).none { it is ChatItem.Suggestions })
    }

    @Test
    fun headerEventsReplaceTheSessionHeader() {
        val timeline = ChatTimeline().apply(dev.proflyder.home.core.model.ChatEvent.HeaderChanged(ChatFixtures.watchHeader(running = true)))
        assertEquals(true, timeline.header?.running)
        val view = SessionHeaders.view(ChatFixtures.watchHeader(error = "таймаут"), ChatFixtures.NOON, zone, requested = false)
        assertEquals(HeaderState.Failed("таймаут"), view.state)
        assertTrue(view.actionEnabled)
        assertEquals(false, view.copy(requested = true).actionEnabled)
        val tomorrow = SessionHeaders.runMoment(ChatFixtures.NOON + 86_400_000, ChatFixtures.NOON, zone)
        assertTrue(tomorrow is RunMoment.Tomorrow)
        assertTrue(SessionHeaders.runMoment(ChatFixtures.NOON + 3 * 86_400_000, ChatFixtures.NOON, zone) is RunMoment.Later)
    }

    @Test
    fun everythingALongPressCanQuoteIsAlsoSwipeQuotable() {
        val messages = ChatFixtures.conversation + ChatFixtures.alert("m9", 9, "critical", resolved = false)
        val items = ChatItems.build(ChatTimeline(messages = messages), zone)
        val alert = items.filterIsInstance<ChatItem.Alert>().single()
        assertEquals("m9", alert.quote()?.messageId)
        items.filterIsInstance<ChatItem.Bubble>().forEach { assertEquals(it.takeIf { b -> b.quotable }, it.quote()) }
        assertEquals(null, items.first { it is ChatItem.Day }.quote())
    }

    @Test
    fun alertsBecomeCardsAndRoutesFocusAMessage() {
        val items = ChatItems.build(ChatTimeline(messages = listOf(ChatFixtures.alert("m1", 1, "critical", resolved = false))), zone)
        val card = items.filterIsInstance<ChatItem.Alert>().single()
        assertEquals("m1", card.asBubble().messageId)
        assertTrue(card.asBubble().quotable)
        assertEquals(ChatLink(ChatRoute.LEGACY_SESSION_ID, "m_7"), ChatRoute.parse("chat/message/m_7"))
        assertEquals(ChatLink("s_1", "m_7"), ChatRoute.parse("chat/session/s_1/message/m_7"))
        assertEquals(ChatLink("s_1", null), ChatRoute.parse("chat/session/s_1"))
        assertEquals(ChatLink("s_1", "m_7", "work"), ChatRoute.parse("chat/session/s_1/message/m_7?instance=work"))
        assertEquals(ChatLink("s_1", null, "work"), ChatRoute.parse(ChatRoute.session("s_1", "work")))
        assertEquals(null, ChatRoute.parse("chat"))
        ChatFocus.request(ChatLink("s_1", "m_7"))
        assertEquals(null, ChatFocus.peek("s_2", null))
        assertEquals("m_7", ChatFocus.peek("s_1", null))
        ChatFocus.clear()
        assertEquals(null, ChatFocus.peek("s_1", null))
    }

    @Test
    fun theSameSessionOfAnotherAssistantIsNotFocused() {
        ChatFocus.setVisibleSession("s_1", "work")
        assertTrue(ChatFocus.isShowing(ChatLink("s_1", null, "work")))
        assertTrue(ChatFocus.isShowing(ChatLink("s_1", null)))
        assertEquals(false, ChatFocus.isShowing(ChatLink("s_1", null, "personal")))
        ChatFocus.clearVisibleSession()
        ChatFocus.request(ChatLink("s_1", "m_7", "personal"))
        assertEquals(null, ChatFocus.peek("s_1", "work"))
        assertEquals("m_7", ChatFocus.peek("s_1", "personal"))
        ChatFocus.clear()
    }

    @Test
    fun aPendingReplyIsTheTypingIndicatorNotAnEmptyBubble() {
        val pending = ChatFixtures.message("a9", 9, ChatRole.ASSISTANT, "", status = ChatStatus.PENDING)
        val items = ChatItems.build(ChatTimeline(messages = listOf(pending)), zone)
        assertEquals(ChatItem.Typing, items.last())
        assertTrue(items.none { it is ChatItem.Bubble })
    }

    @Test
    fun aQueuedMessageKeepsItsKeyWhenTheServerEchoesIt() {
        val queued = ChatItems.build(ChatTimeline(outbox = listOf(Outgoing("c7", "Привет", null, ChatFixtures.NOON))), zone)
        val echoed = ChatItems.build(
            ChatTimeline(messages = listOf(ChatFixtures.message("u1", 1, ChatRole.USER, "Привет", clientId = "c7"))),
            zone,
        )
        val before = queued.filterIsInstance<ChatItem.Bubble>().single()
        val after = echoed.filterIsInstance<ChatItem.Bubble>().single()
        assertEquals(before.key, after.key)
        assertEquals(BubbleState.QUEUED, before.state)
        assertEquals(BubbleState.SENT, after.state)
    }
}
