package dev.proflyder.home.feature.chat

import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

data class ChatLink(val sessionId: String?, val messageId: String?, val instance: String? = null)

object ChatRoute {
    const val FEATURE_ID: String = "chat"
    const val ROOT: String = FEATURE_ID
    const val ARCHIVE: String = "chat/archive"
    const val SESSION: String = "session"
    const val MESSAGE: String = "message"
    const val LEGACY_SESSION_ID: String = "home-app"

    private const val INSTANCE_QUERY: String = "instance="

    fun session(sessionId: String, instance: String? = null): String =
        "$ROOT/$SESSION/$sessionId" + instance?.let { "?$INSTANCE_QUERY$it" }.orEmpty()

    fun parse(route: String): ChatLink? = parsePath(route.substringBefore('?'))?.copy(instance = instanceOf(route.substringAfter('?', "")))

    private fun instanceOf(query: String): String? = query.split('&')
        .firstOrNull { it.startsWith(INSTANCE_QUERY) }
        ?.removePrefix(INSTANCE_QUERY)
        ?.ifBlank { null }

    private fun parsePath(path: String): ChatLink? {
        val parts = path.trim('/').split('/')
        if (parts.firstOrNull() != ROOT) return null
        return when {
            parts.size == 3 && parts[1] == MESSAGE -> ChatLink(LEGACY_SESSION_ID, parts[2].ifBlank { null })
            parts.size == 3 && parts[1] == SESSION -> ChatLink(parts[2].ifBlank { null }, null)
            parts.size == 5 && parts[1] == SESSION && parts[3] == MESSAGE -> ChatLink(parts[2].ifBlank { null }, parts[4].ifBlank { null })
            else -> null
        }
    }
}

object ChatFocus {
    private val pending = AtomicReference<ChatLink?>(null)
    private val visibleSession = AtomicReference<ChatLink?>(null)
    private val listVisible = AtomicBoolean(false)

    fun isShowing(link: ChatLink): Boolean = listVisible.get() || visibleSession.get()?.isSameSession(link) == true

    fun request(link: ChatLink) {
        pending.set(link.takeIf { it.messageId != null })
    }

    fun clear() = pending.set(null)

    fun peek(sessionId: String, instance: String?): String? =
        pending.get()?.takeIf { it.isSameSession(ChatLink(sessionId, null, instance)) }?.messageId

    fun setListVisible(value: Boolean) {
        listVisible.set(value)
    }

    fun setVisibleSession(sessionId: String, instance: String?) = visibleSession.set(ChatLink(sessionId, null, instance))

    fun clearVisibleSession() = visibleSession.set(null)

    private fun ChatLink.isSameSession(other: ChatLink): Boolean =
        sessionId != null && sessionId == other.sessionId && (instance == null || other.instance == null || instance == other.instance)
}
