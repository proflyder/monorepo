package dev.proflyder.home.feature.chat.data

import dev.proflyder.home.core.model.ChatEvent
import dev.proflyder.home.core.model.ChatSession
import dev.proflyder.home.core.model.ChatSessionPatch
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.network.StreamUnauthorizedException
import dev.proflyder.home.core.runtime.Backoff
import dev.proflyder.home.core.runtime.reconnecting
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.shareIn
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.transform
import kotlinx.coroutines.flow.update

internal object ChatSessions {
    const val LEGACY_ID = "home-app"
    const val LIVE_ONLY_CURSOR = Long.MAX_VALUE
    const val REFRESH_DEBOUNCE_MILLIS = 400L
}

internal data class SessionsSnapshot(
    val active: List<ChatSession> = emptyList(),
    val archived: List<ChatSession> = emptyList(),
    val loaded: Boolean = false,
    val failure: RemoteFailure? = null,
) {
    fun find(id: String): ChatSession? = active.firstOrNull { it.id == id } ?: archived.firstOrNull { it.id == id }

    fun with(session: ChatSession): SessionsSnapshot {
        val others = without(session.id)
        return when (session.archived) {
            true -> others.copy(archived = (others.archived + session).ordered())
            false -> others.copy(active = (others.active + session).ordered())
        }
    }

    fun without(id: String): SessionsSnapshot =
        copy(active = active.filterNot { it.id == id }, archived = archived.filterNot { it.id == id })
}

internal fun List<ChatSession>.ordered(): List<ChatSession> =
    sortedWith(
        compareByDescending<ChatSession> { it.speaker }
            .thenByDescending { it.alerts }
            .thenByDescending { it.pinned }
            .thenByDescending { it.updatedAtMillis },
    )

internal interface ChatSessionsRepository {
    fun sessionsOf(instance: String?): Flow<SessionsSnapshot>

    fun session(key: ConversationKey): Flow<ChatSession>

    suspend fun refresh(instance: String?): Outcome<Unit>

    suspend fun create(instance: String?): Outcome<ChatSession>

    suspend fun update(key: ConversationKey, patch: ChatSessionPatch): Outcome<ChatSession>

    suspend fun delete(key: ConversationKey): Outcome<Unit>
}

internal class LiveChatSessionsRepository(
    private val clients: InstanceClients,
    private val scope: CoroutineScope,
    private val instance: Flow<String?> = flowOf(null),
    private val currentInstance: () -> String? = { null },
    private val backoff: Backoff = Backoff(),
) : ChatSessionsRepository {
    private val snapshots = MutableStateFlow<Map<String?, SessionsSnapshot>>(emptyMap())

    private val live: Flow<Nothing> by lazy {
        instanceUpdates().shareIn(scope, SharingStarted.WhileSubscribed(LIVE_STOP_MILLIS))
    }

    override fun sessionsOf(instance: String?): Flow<SessionsSnapshot> =
        merge(snapshots.map { it[instance] ?: SessionsSnapshot() }.distinctUntilChanged(), live)

    override fun session(key: ConversationKey): Flow<ChatSession> =
        merge(sessionsOf(key.instance), loadUnselected(key.instance)).mapNotNull { it.find(key.sessionId) }.distinctUntilChanged()

    private fun loadUnselected(instance: String?): Flow<Nothing> = flow {
        if (instance != currentInstance()) refresh(instance)
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    private fun instanceUpdates(): Flow<Nothing> = instance.distinctUntilChanged().flatMapLatest(::liveUpdates)

    private fun updateSnapshot(id: String?, change: (SessionsSnapshot) -> SessionsSnapshot) {
        snapshots.update { it + (id to change(it[id] ?: SessionsSnapshot())) }
    }

    override suspend fun refresh(instance: String?): Outcome<Unit> = coroutineScope {
        val active = async { clients.of(instance).sessions(archived = false) }
        val archived = async { clients.of(instance).sessions(archived = true) }
        combineLists(instance, active.await(), archived.await())
    }

    private fun combineLists(
        target: String?,
        active: Outcome<List<ChatSession>>,
        archived: Outcome<List<ChatSession>>,
    ): Outcome<Unit> {
        val failure = (active as? Outcome.Failure ?: archived as? Outcome.Failure)
        if (failure != null) return failure.also { updateSnapshot(target) { it.copy(failure = failure.failure) } }
        val activeList = (active as Outcome.Success).value
        val archivedList = (archived as Outcome.Success).value
        updateSnapshot(target) { SessionsSnapshot(activeList.ordered(), archivedList.ordered(), loaded = true) }
        return Outcome.Success(Unit)
    }

    override suspend fun create(instance: String?): Outcome<ChatSession> =
        clients.of(instance).createSession(title = null).also { remember(instance, it) }

    override suspend fun update(key: ConversationKey, patch: ChatSessionPatch): Outcome<ChatSession> =
        clients.of(key.instance).patchSession(key.sessionId, patch).also { remember(key.instance, it) }

    override suspend fun delete(key: ConversationKey): Outcome<Unit> =
        clients.of(key.instance).deleteSession(key.sessionId).also { result ->
            if (result is Outcome.Success) updateSnapshot(key.instance) { it.without(key.sessionId) }
        }

    private fun remember(instance: String?, result: Outcome<ChatSession>) {
        if (result is Outcome.Success) updateSnapshot(instance) { it.with(result.value) }
    }

    @OptIn(FlowPreview::class)
    private fun liveUpdates(instance: String?): Flow<Nothing> {
        val events = flow { emitAll(connectEvents(instance)) }
            .reconnecting(backoff) { it !is StreamUnauthorizedException }
            .catch { if (it !is StreamUnauthorizedException) throw it }
            .onEach { applySession(instance, it) }
        return events.filter { it is ChatEvent.Upsert }
            .debounce(ChatSessions.REFRESH_DEBOUNCE_MILLIS)
            .transform { refresh(instance) }
    }

    private suspend fun connectEvents(instance: String?): Flow<ChatEvent> {
        refresh(instance)
        return clients.of(instance).events(sessionId = null, after = ChatSessions.LIVE_ONLY_CURSOR)
    }

    private fun applySession(instance: String?, event: ChatEvent) {
        when (event) {
            is ChatEvent.SessionChanged -> updateSnapshot(instance) { it.with(event.session) }
            is ChatEvent.SessionRemoved -> updateSnapshot(instance) { it.without(event.id) }
            is ChatEvent.Upsert, is ChatEvent.Delta, is ChatEvent.Tool, is ChatEvent.HeaderChanged -> Unit
        }
    }
}
