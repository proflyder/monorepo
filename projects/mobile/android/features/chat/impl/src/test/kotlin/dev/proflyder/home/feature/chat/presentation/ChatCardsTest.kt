package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.ChatActionStyle
import dev.proflyder.home.core.model.ChatCardState
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.data.ChatTimeline
import dev.proflyder.home.feature.chat.impl.R
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import com.google.android.material.R as MaterialR

class ChatCardsTest {
    private val zone = ZoneOffset.ofHours(5)

    private fun items(acting: Set<String> = emptySet()): List<ChatItem> = ChatItems.build(
        ChatTimeline(
            messages = listOf(
                ChatFixtures.message("m1", 1, ChatRole.ASSISTANT, "**Старая карточка** без модели"),
                ChatFixtures.card("m2", 2, ChatFixtures.watchCard, "**Релиз 7.2**"),
                ChatFixtures.card("m3", 3, ChatFixtures.doneCard),
                ChatFixtures.alert("m4", 4, "critical", resolved = false),
            ),
            loaded = true,
        ),
        zone,
        acting = acting,
    ).filterNot { it is ChatItem.Day }

    @Test
    fun cardMessagesBecomeCardItemsAndOldMessagesStayBubbles() {
        val shown = items()
        assertTrue(shown[0] is ChatItem.Bubble)
        assertEquals("**Старая карточка** без модели", (shown[0] as ChatItem.Bubble).text)
        val card = shown[1] as ChatItem.Card
        assertEquals("m2", card.messageId)
        assertEquals(listOf("draft", "explain", "to-track"), card.card.actions.map { it.id })
        assertTrue(card.enabled)
        assertTrue(shown[3] is ChatItem.Alert)
    }

    @Test
    fun pendingAndSettledCardsAreDisabled() {
        val shown = items(acting = setOf("m2"))
        val pending = shown[1] as ChatItem.Card
        assertTrue(pending.pending)
        assertFalse(pending.enabled)
        val done = shown[2] as ChatItem.Card
        assertFalse(done.pending)
        assertFalse(done.enabled)
        assertEquals(ChatCardState.DONE, done.card.state)
    }

    @Test
    fun aCardQuotesItsPlainTextFallback() {
        val card = items()[1]
        val quote = card.quote()
        assertEquals("m2", quote?.messageId)
        assertEquals("**Релиз 7.2**", quote?.text)
        assertEquals("m2", card.messageId())
    }

    @Test
    fun linksStatesAndStylesMapToMarkdownStringsAndColors() {
        val links = cardLinks(ChatFixtures.watchCard).orEmpty().split(" · ")
        assertEquals(2, links.size)
        assertTrue(links[0].contains("RM-8148") && links[0].endsWith("(https://tracker.example.org/RM-8148)"))
        assertTrue(links[1].contains("PR 552") && links[1].endsWith("(https://git.example.org/pr/552)"))
        assertNull(cardLinks(ChatFixtures.replyCard))
        assertNull(cardStateLabel(ChatCardState.OPEN))
        assertEquals(R.string.chat_card_done, cardStateLabel(ChatCardState.DONE))
        assertEquals(R.string.chat_card_expired, cardStateLabel(ChatCardState.EXPIRED))
        assertEquals(androidx.appcompat.R.attr.colorPrimary, actionColor(ChatActionStyle.PRIMARY))
        assertEquals(androidx.appcompat.R.attr.colorError, actionColor(ChatActionStyle.DANGER))
        assertEquals(MaterialR.attr.colorOnSurfaceVariant, actionColor(ChatActionStyle.SECONDARY))
    }
}
