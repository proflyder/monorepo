package dev.proflyder.home.core.model

enum class ChatRole { USER, ASSISTANT, SYSTEM }

enum class ChatKind { TEXT, ALERT, VOICE, IMAGE, FILE }

enum class ChatAttachmentKind { VOICE, IMAGE, FILE }

data class ChatAttachment(
    val id: String,
    val kind: ChatAttachmentKind,
    val mime: String,
    val size: Long,
    val name: String,
    val durationMs: Long?,
)

data class ChatAlert(
    val fingerprint: String,
    val name: String,
    val severity: String,
    val resolved: Boolean,
    val summary: String,
    val description: String,
    val namespace: String,
    val target: String,
    val startsAtMillis: Long,
    val endsAtMillis: Long?,
    val runbookUrl: String,
)

enum class ChatStatus { PENDING, STREAMING, DONE, FAILED }

enum class ChatCardState { OPEN, DONE, EXPIRED }

enum class ChatActionStyle { PRIMARY, SECONDARY, DANGER }

data class ChatCardLink(
    val label: String,
    val url: String,
)

data class ChatCardAction(
    val id: String,
    val label: String,
    val style: ChatActionStyle = ChatActionStyle.SECONDARY,
    val confirm: String? = null,
)

data class ChatCardReply(
    val label: String,
    val draft: String,
)

data class ChatCard(
    val title: String,
    val meta: String? = null,
    val body: String = "",
    val links: List<ChatCardLink> = emptyList(),
    val actions: List<ChatCardAction> = emptyList(),
    val reply: ChatCardReply? = null,
    val state: ChatCardState = ChatCardState.OPEN,
    val stateNote: String? = null,
) {
    val open: Boolean get() = state == ChatCardState.OPEN
}

data class ChatQuote(
    val id: String,
    val role: ChatRole,
    val text: String,
)

data class ChatMessage(
    val id: String,
    val sessionId: String = "",
    val seq: Long,
    val version: Long,
    val clientId: String?,
    val role: ChatRole,
    val kind: ChatKind,
    val text: String,
    val replyTo: ChatQuote?,
    val status: ChatStatus,
    val errorKey: String?,
    val createdAtMillis: Long,
    val updatedAtMillis: Long,
    val attachments: List<ChatAttachment> = emptyList(),
    val transcript: String? = null,
    val alert: ChatAlert? = null,
    val card: ChatCard? = null,
    val suggestions: List<ChatSuggestion> = emptyList(),
)

data class ChatSuggestion(
    val label: String,
    val text: String,
)

data class ChatCommandOption(
    val value: String,
    val label: String,
    val nextRunMillis: Long? = null,
)

data class ChatCommand(
    val name: String,
    val description: String,
    val args: String? = null,
    val options: List<ChatCommandOption> = emptyList(),
) {
    val takesArgs: Boolean get() = args != null
}

enum class ChatHeaderKind { WATCH, TRACKS, OTHER }

enum class ChatHeaderActionKind { RUN, SYNC, OTHER }

data class ChatHeaderAction(
    val kind: ChatHeaderActionKind,
    val label: String,
    val watchId: String? = null,
    val command: String? = null,
)

data class ChatStatusCount(
    val status: String,
    val label: String,
    val count: Int,
)

data class ChatSessionHeader(
    val sessionId: String,
    val kind: ChatHeaderKind,
    val title: String,
    val nextRunMillis: Long? = null,
    val running: Boolean = false,
    val lastRunMillis: Long? = null,
    val lastError: String? = null,
    val counts: List<ChatStatusCount> = emptyList(),
    val actions: List<ChatHeaderAction> = emptyList(),
)

enum class ChatRunResult { STARTED, BUSY }

data class ChatPage(
    val messages: List<ChatMessage>,
    val hasMore: Boolean,
    val cursor: Long,
)

data class ChatSent(
    val message: ChatMessage,
    val reply: ChatMessage,
)

sealed interface ChatEvent {
    data class Upsert(val message: ChatMessage) : ChatEvent

    data class Delta(val id: String, val offset: Int, val text: String) : ChatEvent

    data class Tool(val id: String, val name: String, val done: Boolean) : ChatEvent

    data class SessionChanged(val session: ChatSession) : ChatEvent

    data class SessionRemoved(val id: String) : ChatEvent

    data class HeaderChanged(val header: ChatSessionHeader) : ChatEvent
}

data class ChatPreview(
    val role: ChatRole,
    val kind: ChatKind,
    val text: String,
    val status: ChatStatus,
)

data class ChatSession(
    val id: String,
    val title: String?,
    val pinned: Boolean,
    val archived: Boolean,
    val preview: ChatPreview?,
    val createdAtMillis: Long,
    val updatedAtMillis: Long,
    val speaker: Boolean = false,
    val alerts: Boolean = false,
) {
    val system: Boolean get() = speaker || alerts
}

data class ChatSessionPatch(
    val title: String? = null,
    val pinned: Boolean? = null,
    val archived: Boolean? = null,
)
