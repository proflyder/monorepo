package dev.proflyder.home.feature.chat.data

import dev.proflyder.home.core.model.ChatSessionPatch
import dev.proflyder.home.core.model.Outcome

internal sealed interface SessionAction {
    data class Rename(val id: String, val title: String) : SessionAction
    data class Pin(val id: String, val pinned: Boolean) : SessionAction
    data class Archive(val id: String, val archived: Boolean) : SessionAction
    data class Delete(val id: String) : SessionAction
}

internal class SessionActions(private val sessions: ChatSessionsRepository, private val forget: suspend (ConversationKey) -> Unit) {
    suspend fun perform(instance: String?, action: SessionAction): Outcome<Unit> = when (action) {
        is SessionAction.Rename -> patch(ConversationKey(instance, action.id), ChatSessionPatch(title = action.title.trim()))
        is SessionAction.Pin -> patch(ConversationKey(instance, action.id), ChatSessionPatch(pinned = action.pinned))
        is SessionAction.Archive -> patch(ConversationKey(instance, action.id), ChatSessionPatch(archived = action.archived))
        is SessionAction.Delete -> delete(ConversationKey(instance, action.id))
    }

    private suspend fun delete(key: ConversationKey): Outcome<Unit> =
        sessions.delete(key).also { if (it is Outcome.Success) forget(key) }

    private suspend fun patch(key: ConversationKey, patch: ChatSessionPatch): Outcome<Unit> = when (val result = sessions.update(key, patch)) {
        is Outcome.Success -> Outcome.Success(Unit)
        is Outcome.Failure -> result
    }
}
