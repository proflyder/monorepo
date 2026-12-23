package dev.proflyder.home.feature.chat.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.RouteGate
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.feature.chat.presentation.search.ChatSearch
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@Inject
class ChatComponents(
    private val client: ChatClient,
    private val dataStore: DataStore<Preferences>,
    private val scope: CoroutineScope,
    private val routeGate: RouteGate,
    internal val assistants: AssistantSwitch,
    context: Context,
) {
    private val conversations = ConcurrentHashMap<String, OpenConversation>()

    private val instance = assistants.choice.map { it.selectedId }.distinctUntilChanged()

    internal val search: ChatSearch = ChatSearch()

    internal val sessions: ChatSessionsRepository = LiveChatSessionsRepository(client, scope, instance, currentInstance = { assistants.choice.value.selectedId })

    init {
        instance.drop(1).onEach { closeAll() }.launchIn(scope)
    }

    private val files = AndroidChatMedia(context, client)

    internal val media: ChatMedia = files

    init {
        val started = System.currentTimeMillis()
        scope.launch { suspendRunCatching { files.sweep(dataStore.queuedChatFiles(), started) } }
    }

    internal val sessionActions: SessionActions = SessionActions(sessions, ::forget)

    internal fun repository(sessionId: String): ChatRepository = conversation(sessionId).repository

    private fun conversation(sessionId: String): OpenConversation = conversations.getOrPut(sessionId) {
        OpenConversation(scope) { LiveChatRepository(sessionId, client, DataStoreChatOutboxStore(dataStore, sessionId), it, routeGate) }
    }

    private fun closeAll() {
        conversations.values.forEach { it.close() }
        conversations.clear()
    }

    private suspend fun forget(sessionId: String) {
        conversation(sessionId).delete()
        conversations.remove(sessionId)
    }
}
