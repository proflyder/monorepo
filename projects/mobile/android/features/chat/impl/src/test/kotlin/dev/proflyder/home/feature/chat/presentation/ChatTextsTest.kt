package dev.proflyder.home.feature.chat.presentation

import org.junit.Assert.assertEquals
import org.junit.Test

class ChatTextsTest {
    @Test
    fun everyKnownKeyHasItsOwnText() {
        val texts = KEYS.associateWith(::knownChatError)
        assertEquals(emptySet<String>(), texts.filterValues { it == null }.keys)
        assertEquals(KEYS.size, texts.values.distinct().size)
    }

    private companion object {
        val KEYS = listOf(
            "chat_text_empty",
            "chat_text_too_long",
            "chat_client_id_invalid",
            "chat_reply_not_found",
            "chat_not_found",
            "chat_not_retryable",
            "chat_upstream_unavailable",
            "chat_upstream_failed",
            "chat_interrupted",
            "chat_storage_failed",
            "chat_attachment_too_large",
            "chat_attachment_unsupported",
            "chat_attachment_not_found",
            "chat_too_many_attachments",
            "chat_voice_format",
            "chat_stt_failed",
            "chat_stopped",
            "chat_session_not_found",
            "chat_title_invalid",
            "chat_not_stoppable",
            "chat_session_protected",
            "chat_card_not_found",
            "chat_action_unknown",
            "chat_action_failed",
            "chat_attachment_missing",
            "chat_attachment_unreadable",
            "chat_voice_playback",
        )
    }
}
