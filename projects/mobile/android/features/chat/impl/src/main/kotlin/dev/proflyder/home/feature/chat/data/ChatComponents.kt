package dev.proflyder.home.feature.chat.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.RouteGate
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
    private val conversations = ConcurrentHashMap<String, ChatRepository>()

    private val instance = assistants.choice.map { it.selectedId }.distinctUntilChanged()

    internal val search: ChatSearch = ChatSearch()

    internal val sessions: ChatSessionsRepository = LiveChatSessionsRepository(client, scope, instance, currentInstance = { assistants.choice.value.selectedId })

    init {
        instance.drop(1).onEach { conversations.clear() }.launchIn(scope)
    }

    internal val media: ChatMedia = AndroidChatMedia(context, client)

    internal val sessionActions: SessionActions = SessionActions(sessions, ::forget)

    internal fun repository(sessionId: String): ChatRepository = conversations.getOrPut(sessionId) {
        LiveChatRepository(sessionId, client, DataStoreChatOutboxStore(dataStore, sessionId), scope, routeGate)
    }

    private fun forget(sessionId: String) {
        conversations.remove(sessionId)
    }
}
