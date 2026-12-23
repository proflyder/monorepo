package dev.proflyder.home.feature.chat.data

import dev.proflyder.home.core.model.ChatAttachment
import dev.proflyder.home.core.model.ChatCommand
import dev.proflyder.home.core.model.ChatRunResult
import dev.proflyder.home.core.model.ChatMessage
import dev.proflyder.home.core.model.ChatPage
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatSent
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StorageReason
import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.ChatSendRequest
import dev.proflyder.home.core.network.RouteGate
import dev.proflyder.home.core.network.StreamUnauthorizedException
import dev.proflyder.home.core.runtime.Backoff
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import dev.proflyder.home.core.model.ChatEvent
import dev.proflyder.home.core.runtime.reconnecting
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.transform
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal class ChatClock(
    val now: () -> Long = System::currentTimeMillis,
    val newClientId: () -> String = { UUID.randomUUID().toString() },
    val backoff: Backoff = Backoff(),
    val io: CoroutineDispatcher = Dispatchers.IO,
)

internal const val CHAT_PAGE_SIZE = 50
internal const val LIVE_STOP_MILLIS = 5_000L
internal const val FAILURE_UNAUTHORIZED = "chat_unauthorized"
internal const val FAILURE_NOT_SENT = "chat_not_sent"

private const val HTTP_NOT_FOUND = 404
private const val HTTP_REQUEST_TIMEOUT = 408
private const val HTTP_TOO_MANY_REQUESTS = 429
private val CLIENT_ERRORS = 400..499
private val TEMPORARY_CLIENT_ERRORS = setOf(HTTP_REQUEST_TIMEOUT, HTTP_TOO_MANY_REQUESTS)

internal const val FAILURE_FILE_MISSING = "chat_attachment_missing"

internal fun RemoteFailure.sendFailureKey(): String? = when (this) {
    is RemoteFailure.Offline, RemoteFailure.Timeout, is RemoteFailure.Tls, is RemoteFailure.ProtocolFailure -> null
    is RemoteFailure.Server -> rejectionKey()
    RemoteFailure.Unauthorized -> FAILURE_UNAUTHORIZED
    is RemoteFailure.ModuleForbidden -> FAILURE_UNAUTHORIZED
    is RemoteFailure.Storage -> reason.sendFailureKey()
    RemoteFailure.NotConfigured, RemoteFailure.RemoteConfig, is RemoteFailure.Validation -> FAILURE_NOT_SENT
}

private fun RemoteFailure.Server.rejectionKey(): String? {
    val permanent = httpStatus in CLIENT_ERRORS && httpStatus !in TEMPORARY_CLIENT_ERRORS
    return if (permanent) reason.ifEmpty { FAILURE_NOT_SENT } else null
}

private fun StorageReason.sendFailureKey(): String = when (this) {
    StorageReason.ATTACHMENT_MISSING -> FAILURE_FILE_MISSING
    StorageReason.TOKEN_ENCRYPTION, StorageReason.SETTINGS_WRITE -> FAILURE_NOT_SENT
}

internal interface ChatRepository {
    val timeline: StateFlow<ChatTimeline>

    suspend fun refresh(): Outcome<Unit>

    suspend fun loadOlder()

    suspend fun loadBackTo(messageId: String): Boolean

    fun send(text: String, replyTo: ChatQuote?, attachments: List<LocalAttachment> = emptyList())

    fun retryOutgoing(clientId: String)

    fun discardOutgoing(clientId: String)

    suspend fun retryReply(id: String): Outcome<Unit>

    suspend fun stop(id: String): Outcome<Unit>

    suspend fun act(messageId: String, action: String, text: String? = null): Outcome<Unit>

    suspend fun commands(): Outcome<List<ChatCommand>>

    suspend fun runWatch(): Outcome<ChatRunResult>
}

internal class LiveChatRepository(
    private val sessionId: String,
    private val client: ChatClient,
    private val outboxStore: ChatOutboxStore,
    private val scope: CoroutineScope,
    private val routeGate: RouteGate,
) : ChatRepository {
    internal var clock: ChatClock = ChatClock()

    private val state = MutableStateFlow(ChatTimeline())
    private val flushLock = Mutex()
    private val olderLock = Mutex()
    private val restoreLock = Mutex()
    private var restored = false

    override val timeline: StateFlow<ChatTimeline> by lazy {
        merge(state, liveUpdates()).stateIn(scope, SharingStarted.WhileSubscribed(LIVE_STOP_MILLIS), state.value)
    }

    internal val snapshot: ChatTimeline get() = state.value

    override suspend fun refresh(): Outcome<Unit> {
        restoreOutbox()
        return when (val page = client.page(sessionId, before = null, limit = CHAT_PAGE_SIZE)) {
            is Outcome.Success -> Outcome.Success(Unit).also { onPage(page.value) }
            is Outcome.Failure -> page.also { failure -> state.update { it.copy(failure = failure.failure) } }
        }
    }

    private fun onPage(page: ChatPage) {
        state.update { it.withPage(page) }
        kick()
    }

    override suspend fun loadOlder() {
        if (!olderLock.isLocked) olderLock.withLock { loadOlderPage() }
    }

    override suspend fun loadBackTo(messageId: String): Boolean = olderLock.withLock {
        while (state.value.messages.none { it.id == messageId }) {
            if (!loadOlderPage()) return false
        }
        true
    }

    private suspend fun loadOlderPage(): Boolean {
        val oldest = state.value.takeIf { it.hasMore }?.oldestSeq ?: return false
        state.update { it.copy(loadingOlder = true) }
        val page = client.page(sessionId, before = oldest, limit = CHAT_PAGE_SIZE)
        state.update { if (page is Outcome.Success) it.withOlder(page.value) else it.copy(loadingOlder = false) }
        return page is Outcome.Success
    }

    override fun send(text: String, replyTo: ChatQuote?, attachments: List<LocalAttachment>) {
        val trimmed = text.trim()
        if (trimmed.isEmpty() && attachments.isEmpty()) return
        val outgoing = Outgoing(clock.newClientId(), trimmed, replyTo, clock.now(), attachments = attachments)
        state.update { it.enqueue(outgoing) }
        persistAndKick()
    }

    override fun retryOutgoing(clientId: String) {
        state.update { it.clearFailure(clientId) }
        persistAndKick()
    }

    override fun discardOutgoing(clientId: String) {
        val discarded = state.value.outbox.filter { it.clientId == clientId }
        state.update { it.remove(clientId) }
        scope.launch {
            persist()
            deleteFiles(discarded)
        }
    }

    override suspend fun retryReply(id: String): Outcome<Unit> = when (val result = client.retry(id)) {
        is Outcome.Success -> Outcome.Success(Unit).also { accept(result.value) }
        is Outcome.Failure -> result
    }

    override suspend fun stop(id: String): Outcome<Unit> = when (val result = client.stop(id)) {
        is Outcome.Success -> Outcome.Success(Unit).also { accept(result.value) }
        is Outcome.Failure -> result
    }

    override suspend fun act(messageId: String, action: String, text: String?): Outcome<Unit> =
        when (val result = client.act(messageId, action, text)) {
            is Outcome.Success -> Outcome.Success(Unit).also { accept(result.value) }
            is Outcome.Failure -> result
        }

    override suspend fun commands(): Outcome<List<ChatCommand>> {
        val result = client.commands(sessionId)
        val unsupported = ((result as? Outcome.Failure)?.failure as? RemoteFailure.Server)?.httpStatus == HTTP_NOT_FOUND
        return if (unsupported) Outcome.Success(emptyList()) else result
    }

    override suspend fun runWatch(): Outcome<ChatRunResult> = client.runSessionWatch(sessionId)

    private suspend fun loadHeader() {
        val header = (client.header(sessionId) as? Outcome.Success)?.value ?: return
        state.update { it.copy(header = header) }
    }

    private fun accept(message: ChatMessage) = state.update { it.upsert(message) }

    private fun liveUpdates(): Flow<Nothing> = flow { emitAll(connectEvents()) }
        .reconnecting(clock.backoff) { it !is StreamUnauthorizedException }
        .catch { if (it !is StreamUnauthorizedException) throw it }
        .transform<ChatEvent, Nothing> { event -> state.update { it.apply(event) } }

    private suspend fun connectEvents(): Flow<ChatEvent> {
        if (!state.value.loaded) refresh()
        loadHeader()
        return client.events(sessionId, state.value.cursor)
    }

    private fun persistAndKick() {
        scope.launch {
            persist()
            flush()
        }
    }

    private fun kick() {
        scope.launch { flush() }
    }

    private suspend fun flush() = flushLock.withLock { drain() }

    private suspend fun drain() {
        var failures = 0L
        while (true) {
            val next = state.value.outbox.firstOrNull { !it.failed } ?: return
            failures = deliver(next, failures)
        }
    }

    private suspend fun deliver(next: Outgoing, failures: Long): Long {
        val pending = next.attachments.firstOrNull { it.uploadedId == null }
            ?: return sendUploaded(next, failures)
        return when (val result = upload(pending)) {
            is Outcome.Success -> failures.also { attached(next, pending, result.value.id) }
            is Outcome.Failure -> undelivered(next, result.failure, failures)
        }
    }

    private suspend fun sendUploaded(next: Outgoing, failures: Long): Long {
        val ids = next.attachments.mapNotNull { it.uploadedId }
        val request = ChatSendRequest(sessionId, next.clientId, next.text, next.replyTo?.id, ids)
        return when (val result = client.send(request)) {
            is Outcome.Success -> 0L.also { delivered(next, result.value) }
            is Outcome.Failure -> undelivered(next, result.failure, failures)
        }
    }

    private suspend fun upload(attachment: LocalAttachment): Outcome<ChatAttachment> {
        val bytes = withContext(clock.io) { File(attachment.path).takeIf { it.isFile }?.readBytes() }
            ?: return Outcome.Failure(RemoteFailure.Storage(StorageReason.ATTACHMENT_MISSING))
        return client.upload(bytes, attachment.mime, attachment.name)
    }

    private suspend fun attached(next: Outgoing, attachment: LocalAttachment, id: String) {
        state.update { it.uploaded(next.clientId, attachment.path, id) }
        persist()
    }

    private suspend fun delivered(next: Outgoing, sent: ChatSent) {
        state.update { it.accept(sent) }
        persist()
        deleteFiles(listOf(next))
    }

    private suspend fun deleteFiles(messages: List<Outgoing>) = withContext(clock.io) {
        messages.flatMap { it.attachments }.forEach { File(it.path).delete() }
    }

    suspend fun clear() {
        restoreOutbox()
        val abandoned = state.value.outbox
        state.update { it.copy(outbox = emptyList()) }
        persist()
        deleteFiles(abandoned)
    }

    private suspend fun undelivered(next: Outgoing, failure: RemoteFailure, failures: Long): Long {
        val key = failure.sendFailureKey() ?: return (failures + 1).also { awaitRoute(failures) }
        state.update { it.markFailed(next.clientId, key) }
        persist()
        return failures
    }

    private suspend fun awaitRoute(failures: Long) {
        routeGate.await()
        delay(clock.backoff.delayFor(failures))
    }

    private suspend fun restoreOutbox() = restoreLock.withLock { restoreOnce() }

    private suspend fun restoreOnce() {
        if (restored) return
        restored = true
        val saved = outboxStore.load().map { it.toOutgoing() }
        state.update { current -> current.copy(outbox = saved + current.outbox) }
    }

    private suspend fun persist() {
        outboxStore.save(state.value.outbox.map { it.toRecord() })
    }
}
