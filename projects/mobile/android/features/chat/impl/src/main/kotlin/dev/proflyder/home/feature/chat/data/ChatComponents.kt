package dev.proflyder.home.feature.chat.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.ChatClients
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
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@Inject
class ChatComponents(
    client: ChatClient,
    instanceClients: ChatClients,
    private val dataStore: DataStore<Preferences>,
    private val scope: CoroutineScope,
    private val routeGate: RouteGate,
    internal val assistants: AssistantSwitch,
    private val context: Context,
) {
    private val conversations = ConcurrentHashMap<ConversationKey, OpenConversation>()

    private val clients = InstanceClients(client, instanceClients)

    private val instance = assistants.choice.map { it.selectedId }.distinctUntilChanged()

    internal val selectedInstance: String? get() = assistants.choice.value.selectedId

    internal val search: ChatSearch = ChatSearch()

    internal val sessions: ChatSessionsRepository = LiveChatSessionsRepository(clients, scope, instance, ::selectedInstance)

    internal val sessionActions: SessionActions = SessionActions(sessions, ::forget)

    init {
        assistants.refresh()
        instance.filterNotNull().drop(1).onEach { closeUnbound() }.launchIn(scope)
        val started = System.currentTimeMillis()
        scope.launch { suspendRunCatching { files(null).sweep(dataStore.queuedChatFiles(), started) } }
    }

    internal fun media(instance: String?): ChatMedia = files(instance)

    internal fun repository(key: ConversationKey): ChatRepository = conversation(key).repository

    private fun files(instance: String?) = AndroidChatMedia(context, clients.of(instance))

    private fun conversation(key: ConversationKey): OpenConversation {
        if (key.instance != null) conversations.remove(key.copy(instance = null))?.close()
        return conversations.getOrPut(key) { open(key) }
    }

    private fun open(key: ConversationKey) = OpenConversation(scope) {
        val outbox = DataStoreChatOutboxStore(dataStore, key.sessionId) { ownerOf(key) }
        LiveChatRepository(key.sessionId, clients.of(key.instance), outbox, it, routeGate)
    }

    private fun ownerOf(key: ConversationKey): OutboxOwner {
        val owner = key.instance ?: selectedInstance
        return OutboxOwner(owner, default = owner == null || owner == assistants.choice.value.defaultId)
    }

    private fun closeUnbound() = conversations.keys.filter { it.instance == null }
        .forEach { conversations.remove(it)?.close() }

    private suspend fun forget(key: ConversationKey) {
        conversation(key).delete()
        conversations.remove(key)
    }
}
