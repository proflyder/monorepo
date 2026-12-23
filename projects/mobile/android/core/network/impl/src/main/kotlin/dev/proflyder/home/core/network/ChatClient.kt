package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.ChatActionStyle
import dev.proflyder.home.core.model.ChatAlert
import dev.proflyder.home.core.model.ChatCard
import dev.proflyder.home.core.model.ChatCardAction
import dev.proflyder.home.core.model.ChatCardLink
import dev.proflyder.home.core.model.ChatCardReply
import dev.proflyder.home.core.model.ChatCardState
import dev.proflyder.home.core.model.ChatCommand
import dev.proflyder.home.core.model.ChatCommandOption
import dev.proflyder.home.core.model.ChatHeaderAction
import dev.proflyder.home.core.model.ChatHeaderActionKind
import dev.proflyder.home.core.model.ChatHeaderKind
import dev.proflyder.home.core.model.ChatRunResult
import dev.proflyder.home.core.model.ChatSessionHeader
import dev.proflyder.home.core.model.ChatStatusCount
import dev.proflyder.home.core.model.ChatSuggestion
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.ChatAttachment
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.model.ChatEvent
import dev.proflyder.home.core.model.ChatKind
import dev.proflyder.home.core.model.ChatMessage
import dev.proflyder.home.core.model.ChatPage
import dev.proflyder.home.core.model.ChatPreview
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatSent
import dev.proflyder.home.core.model.ChatSession
import dev.proflyder.home.core.model.ChatSessionPatch
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.model.Outcome
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.Flow
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.ResponseBody
import okio.BufferedSource
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query

@Serializable
internal data class ChatQuoteDto(
    val id: String = "",
    val role: String = "",
    val text: String = "",
)

@Serializable
internal data class ChatAttachmentDto(
    val id: String = "",
    val kind: String = "",
    val mime: String = "",
    val size: Long = 0,
    val name: String = "",
    val durationMs: Long? = null,
)

@Serializable
internal data class ChatAlertDto(
    val fingerprint: String = "",
    val name: String = "",
    val severity: String = "",
    val status: String = "",
    val summary: String = "",
    val description: String = "",
    val namespace: String = "",
    @SerialName("object") val target: String = "",
    val startsAt: Long = 0,
    val endsAt: Long? = null,
    val runbookUrl: String = "",
)

@Serializable
internal data class ChatCardLinkDto(
    val label: String = "",
    val url: String = "",
)

@Serializable
internal data class ChatCardActionDto(
    val id: String = "",
    val label: String = "",
    val style: String = "",
    val confirm: String? = null,
)

@Serializable
internal data class ChatCardReplyDto(
    val label: String = "",
    val draft: String = "",
)

@Serializable
internal data class ChatCardDto(
    val title: String = "",
    val meta: String? = null,
    val body: String = "",
    val links: List<ChatCardLinkDto> = emptyList(),
    val actions: List<ChatCardActionDto> = emptyList(),
    val reply: ChatCardReplyDto? = null,
    val state: String = "",
    val stateNote: String? = null,
)

@Serializable
internal data class ChatActionRequestDto(
    val text: String? = null,
)

@Serializable
internal data class ChatMessageDto(
    val id: String = "",
    val sessionId: String = "",
    val seq: Long = 0,
    val version: Long = 0,
    val clientId: String? = null,
    val role: String = "",
    val kind: String = "",
    val text: String = "",
    val replyTo: ChatQuoteDto? = null,
    val status: String = "",
    val error: String? = null,
    val createdAt: Long = 0,
    val updatedAt: Long = 0,
    val attachments: List<ChatAttachmentDto> = emptyList(),
    val transcript: String? = null,
    val alert: ChatAlertDto? = null,
    val card: ChatCardDto? = null,
    val suggestions: List<ChatSuggestionDto> = emptyList(),
)

@Serializable
internal data class ChatSuggestionDto(
    val label: String = "",
    val text: String = "",
)

@Serializable
internal data class ChatCommandOptionDto(
    val value: String = "",
    val label: String = "",
    val nextRun: Long? = null,
)

@Serializable
internal data class ChatCommandDto(
    val name: String = "",
    val description: String = "",
    val args: String? = null,
    val options: List<ChatCommandOptionDto> = emptyList(),
)

@Serializable
internal data class ChatCommandListDto(
    val commands: List<ChatCommandDto> = emptyList(),
)

@Serializable
internal data class ChatHeaderActionDto(
    val kind: String = "",
    val label: String = "",
    val watchId: String? = null,
    val command: String? = null,
)

@Serializable
internal data class ChatStatusCountDto(
    val status: String = "",
    val label: String = "",
    val count: Int = 0,
)

@Serializable
internal data class ChatSessionHeaderDto(
    val sessionId: String = "",
    val kind: String = "",
    val title: String = "",
    val nextRun: Long? = null,
    val running: Boolean = false,
    val lastRun: Long? = null,
    val lastError: String? = null,
    val counts: List<ChatStatusCountDto> = emptyList(),
    val actions: List<ChatHeaderActionDto> = emptyList(),
)

@Serializable
internal data class ChatHeaderResponseDto(
    val header: ChatSessionHeaderDto? = null,
)

@Serializable
internal data class WatchRunDto(
    val id: String = "",
    val status: String = "",
)

@Serializable
internal data class ChatPageDto(
    val messages: List<ChatMessageDto> = emptyList(),
    val hasMore: Boolean = false,
    val cursor: Long = 0,
)

@Serializable
internal data class ChatSendRequestDto(
    val sessionId: String,
    val clientId: String,
    val text: String,
    val replyTo: String? = null,
    val attachments: List<String> = emptyList(),
)

@Serializable
internal data class ChatSendResponseDto(
    val message: ChatMessageDto = ChatMessageDto(),
    val reply: ChatMessageDto = ChatMessageDto(),
)

@Serializable
internal data class ChatDeltaDto(
    val id: String = "",
    val offset: Int = 0,
    val text: String = "",
)

@Serializable
internal data class ChatPreviewDto(
    val role: String = "",
    val kind: String = "",
    val text: String = "",
    val status: String = "",
)

@Serializable
internal data class ChatSessionDto(
    val id: String = "",
    val title: String? = null,
    val pinned: Boolean = false,
    val archived: Boolean = false,
    val preview: ChatPreviewDto? = null,
    val createdAt: Long = 0,
    val updatedAt: Long = 0,
    val kind: String? = null,
)

@Serializable
internal data class ChatSessionListDto(
    val sessions: List<ChatSessionDto> = emptyList(),
)

@Serializable
internal data class ChatSessionCreateDto(
    val title: String? = null,
)

@Serializable
internal data class ChatSessionPatchDto(
    val title: String? = null,
    val pinned: Boolean? = null,
    val archived: Boolean? = null,
)

@Serializable
internal data class ChatToolDto(
    val id: String = "",
    val name: String = "",
    val done: Boolean = false,
)

@Serializable
internal data class ChatRemovedDto(
    val id: String = "",
)

internal interface ChatApi {
    @Idempotent
    @GET("v1/chat/messages")
    suspend fun page(
        @Query("session") session: String,
        @Query("before") before: Long?,
        @Query("limit") limit: Int,
    ): Outcome<ChatPageDto>

    @POST("v1/chat/messages/{id}/stop")
    suspend fun stop(@Path("id") id: String, @Body body: EmptyBody): Outcome<ChatMessageDto>

    @POST("v1/chat/messages/{id}/actions/{action}")
    suspend fun act(
        @Path("id") id: String,
        @Path("action") action: String,
        @Body body: ChatActionRequestDto,
    ): Outcome<ChatMessageDto>

    @Idempotent
    @GET("v1/chat/sessions/{id}/commands")
    suspend fun commands(@Path("id") id: String): Outcome<ChatCommandListDto>

    @Idempotent
    @GET("v1/chat/sessions/{id}/header")
    suspend fun header(@Path("id") id: String): Outcome<ChatHeaderResponseDto>

    @POST("v1/chat/sessions/{id}/run")
    suspend fun runSessionWatch(@Path("id") id: String, @Body body: EmptyBody): Outcome<WatchRunDto>

    @Idempotent
    @GET("v1/chat/sessions")
    suspend fun sessions(@Query("archived") archived: Boolean): Outcome<ChatSessionListDto>

    @POST("v1/chat/sessions")
    suspend fun createSession(@Body body: ChatSessionCreateDto): Outcome<ChatSessionDto>

    @PATCH("v1/chat/sessions/{id}")
    suspend fun patchSession(@Path("id") id: String, @Body body: ChatSessionPatchDto): Outcome<ChatSessionDto>

    @DELETE("v1/chat/sessions/{id}")
    suspend fun deleteSession(@Path("id") id: String): Outcome<ChatRemovedDto>

    @POST("v1/chat/messages")
    suspend fun send(@Body body: ChatSendRequestDto): Outcome<ChatSendResponseDto>

    @POST("v1/chat/messages/{id}/retry")
    suspend fun retry(@Path("id") id: String, @Body body: EmptyBody): Outcome<ChatMessageDto>

    @POST("v1/chat/attachments")
    suspend fun upload(@Query("name") name: String, @Body body: RequestBody): Outcome<ChatAttachmentDto>

    @Idempotent
    @GET("v1/chat/attachments/{id}")
    suspend fun download(@Path("id") id: String): Outcome<ResponseBody>
}

internal fun String.toChatRole(): ChatRole = when (this) {
    "user" -> ChatRole.USER
    "assistant" -> ChatRole.ASSISTANT
    else -> ChatRole.SYSTEM
}

internal fun String.toChatKind(): ChatKind = when (this) {
    "alert" -> ChatKind.ALERT
    "voice" -> ChatKind.VOICE
    "image" -> ChatKind.IMAGE
    "file" -> ChatKind.FILE
    else -> ChatKind.TEXT
}

internal fun ChatAttachmentDto.toDomain(): ChatAttachment = ChatAttachment(
    id = id,
    kind = when (kind) {
        "voice" -> ChatAttachmentKind.VOICE
        "image" -> ChatAttachmentKind.IMAGE
        else -> ChatAttachmentKind.FILE
    },
    mime = mime,
    size = size,
    name = name,
    durationMs = durationMs,
)

internal fun String.toChatStatus(): ChatStatus = when (this) {
    "pending" -> ChatStatus.PENDING
    "streaming" -> ChatStatus.STREAMING
    "failed" -> ChatStatus.FAILED
    else -> ChatStatus.DONE
}

internal fun String.toCardState(): ChatCardState = when (this) {
    "", "open" -> ChatCardState.OPEN
    "done" -> ChatCardState.DONE
    else -> ChatCardState.EXPIRED
}

internal fun String.toActionStyle(): ChatActionStyle = when (this) {
    "primary" -> ChatActionStyle.PRIMARY
    "danger" -> ChatActionStyle.DANGER
    else -> ChatActionStyle.SECONDARY
}

internal fun ChatCardDto.toDomain(): ChatCard = ChatCard(
    title = title,
    meta = meta?.takeIf { it.isNotBlank() },
    body = body,
    links = links.filter { it.url.isNotBlank() }.map { ChatCardLink(it.label.ifBlank { it.url }, it.url) },
    actions = actions.filter { it.id.isNotBlank() }.map { ChatCardAction(it.id, it.label, it.style.toActionStyle(), it.confirm) },
    reply = reply?.let { ChatCardReply(it.label, it.draft) },
    state = state.toCardState(),
    stateNote = stateNote?.takeIf { it.isNotBlank() },
)

internal fun ChatMessageDto.toDomain(): ChatMessage = ChatMessage(
    id = id,
    sessionId = sessionId,
    seq = seq,
    version = version,
    clientId = clientId,
    role = role.toChatRole(),
    kind = kind.toChatKind(),
    text = text,
    replyTo = replyTo?.let { ChatQuote(it.id, it.role.toChatRole(), it.text) },
    status = status.toChatStatus(),
    errorKey = error,
    createdAtMillis = createdAt,
    updatedAtMillis = updatedAt,
    attachments = attachments.map { it.toDomain() },
    transcript = transcript,
    alert = alert?.let {
        ChatAlert(
            fingerprint = it.fingerprint,
            name = it.name,
            severity = it.severity,
            resolved = it.status == "resolved",
            summary = it.summary,
            description = it.description,
            namespace = it.namespace,
            target = it.target,
            startsAtMillis = it.startsAt,
            endsAtMillis = it.endsAt,
            runbookUrl = it.runbookUrl,
        )
    },
    card = card?.toDomain(),
    suggestions = suggestions.filter { it.text.isNotBlank() }.map { ChatSuggestion(it.label.ifBlank { it.text }, it.text) },
)

internal fun ChatCommandDto.toDomain(): ChatCommand = ChatCommand(
    name = name,
    description = description,
    args = args,
    options = options.filter { it.value.isNotBlank() }.map { ChatCommandOption(it.value, it.label.ifBlank { it.value }, it.nextRun) },
)

internal fun String.toHeaderKind(): ChatHeaderKind = when (this) {
    "watch" -> ChatHeaderKind.WATCH
    "tracks" -> ChatHeaderKind.TRACKS
    else -> ChatHeaderKind.OTHER
}

internal fun String.toHeaderActionKind(): ChatHeaderActionKind = when (this) {
    "run" -> ChatHeaderActionKind.RUN
    "sync" -> ChatHeaderActionKind.SYNC
    else -> ChatHeaderActionKind.OTHER
}

internal fun ChatSessionHeaderDto.toDomain(): ChatSessionHeader = ChatSessionHeader(
    sessionId = sessionId,
    kind = kind.toHeaderKind(),
    title = title,
    nextRunMillis = nextRun,
    running = running,
    lastRunMillis = lastRun,
    lastError = lastError?.takeIf { it.isNotBlank() },
    counts = counts.map { ChatStatusCount(it.status, it.label, it.count) },
    actions = actions.map { ChatHeaderAction(it.kind.toHeaderActionKind(), it.label, it.watchId, it.command) },
)

internal fun Outcome<WatchRunDto>.toRunResult(): Outcome<ChatRunResult> = when (this) {
    is Outcome.Success -> Outcome.Success(ChatRunResult.STARTED)
    is Outcome.Failure -> busyOr(failure)
}

private fun busyOr(failure: RemoteFailure): Outcome<ChatRunResult> = when ((failure as? RemoteFailure.Server)?.httpStatus) {
    HTTP_CONFLICT -> Outcome.Success(ChatRunResult.BUSY)
    else -> Outcome.Failure(failure)
}

private const val HTTP_CONFLICT = 409

internal fun ChatSessionDto.toDomain(): ChatSession = ChatSession(
    id = id,
    title = title?.takeIf { it.isNotBlank() },
    pinned = pinned,
    archived = archived,
    preview = preview?.let { ChatPreview(it.role.toChatRole(), it.kind.toChatKind(), it.text, it.status.toChatStatus()) },
    createdAtMillis = createdAt,
    updatedAtMillis = updatedAt,
    speaker = kind == SPEAKER_SESSION_KIND,
    alerts = kind == ALERTS_SESSION_KIND,
)

private const val SPEAKER_SESSION_KIND = "speaker"
private const val ALERTS_SESSION_KIND = "alerts"

internal fun ChatPageDto.toDomain(): ChatPage =
    ChatPage(messages.map { it.toDomain() }, hasMore, cursor)

internal class ChatSseReader {
    private var name = ""
    private val data = StringBuilder()

    fun line(line: String): ChatEvent? = when {
        line.isEmpty() -> flush()
        line.startsWith(":") -> null
        line.startsWith("event:") -> null.also { name = line.removePrefix("event:").trim() }
        line.startsWith("data:") -> null.also { appendData(line.removePrefix("data:")) }
        else -> null
    }

    private fun appendData(value: String) {
        if (data.isNotEmpty()) data.append('\n')
        data.append(value.removePrefix(" "))
    }

    private fun flush(): ChatEvent? {
        val event = decode(name, data.toString())
        name = ""
        data.setLength(0)
        return event
    }

    private fun decode(event: String, payload: String): ChatEvent? = when (event) {
        "message" -> ChatEvent.Upsert(NetworkJson.decodeFromString(ChatMessageDto.serializer(), payload).toDomain())
        "delta" -> NetworkJson.decodeFromString(ChatDeltaDto.serializer(), payload).toEvent()
        "tool" -> NetworkJson.decodeFromString(ChatToolDto.serializer(), payload).let { ChatEvent.Tool(it.id, it.name, it.done) }
        "session" -> ChatEvent.SessionChanged(NetworkJson.decodeFromString(ChatSessionDto.serializer(), payload).toDomain())
        "session_removed" -> ChatEvent.SessionRemoved(NetworkJson.decodeFromString(ChatRemovedDto.serializer(), payload).id)
        "header" -> ChatEvent.HeaderChanged(NetworkJson.decodeFromString(ChatSessionHeaderDto.serializer(), payload).toDomain())
        else -> null
    }

    private fun ChatDeltaDto.toEvent(): ChatEvent = ChatEvent.Delta(id, offset, text)
}

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpChatClients(private val http: HomeHttp) : ChatClients {
    override fun forInstance(instance: String): ChatClient = InstanceChatClient(http, instance)
}

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpChatClient(http: HomeHttp) : ChatClient by InstanceChatClient(http, instance = null)

private class InstanceChatClient(private val http: HomeHttp, private val instance: String?) : ChatClient {
    private val api: ChatApi by lazy { http.rest(ChatApi::class, Target.Control, instance = instance) }

    override suspend fun page(sessionId: String, before: Long?, limit: Int): Outcome<ChatPage> =
        api.page(sessionId, before, limit).mapResult { it.toDomain() }

    override suspend fun send(request: ChatSendRequest): Outcome<ChatSent> =
        api.send(ChatSendRequestDto(request.sessionId, request.clientId, request.text, request.replyTo, request.attachments))
            .mapResult { ChatSent(it.message.toDomain(), it.reply.toDomain()) }

    override suspend fun upload(bytes: ByteArray, mime: String, name: String): Outcome<ChatAttachment> =
        api.upload(name, bytes.toRequestBody(mime.toMediaType())).mapResult { it.toDomain() }

    override suspend fun download(id: String): Outcome<ByteArray> =
        api.download(id).mapResult { body -> body.use { it.bytes() } }

    override suspend fun retry(id: String): Outcome<ChatMessage> =
        api.retry(id, EmptyBody).mapResult { it.toDomain() }

    override suspend fun stop(id: String): Outcome<ChatMessage> =
        api.stop(id, EmptyBody).mapResult { it.toDomain() }

    override suspend fun act(messageId: String, action: String, text: String?): Outcome<ChatMessage> =
        api.act(messageId, action, ChatActionRequestDto(text)).mapResult { it.toDomain() }

    override suspend fun sessions(archived: Boolean): Outcome<List<ChatSession>> =
        api.sessions(archived).mapResult { list -> list.sessions.map { it.toDomain() } }

    override suspend fun createSession(title: String?): Outcome<ChatSession> =
        api.createSession(ChatSessionCreateDto(title)).mapResult { it.toDomain() }

    override suspend fun patchSession(id: String, patch: ChatSessionPatch): Outcome<ChatSession> =
        api.patchSession(id, ChatSessionPatchDto(patch.title, patch.pinned, patch.archived)).mapResult { it.toDomain() }

    override suspend fun deleteSession(id: String): Outcome<Unit> =
        api.deleteSession(id).mapResult { }

    override suspend fun commands(sessionId: String): Outcome<List<ChatCommand>> =
        api.commands(sessionId).mapResult { list -> list.commands.filter { it.name.isNotBlank() }.map { it.toDomain() } }

    override suspend fun header(sessionId: String): Outcome<ChatSessionHeader?> =
        api.header(sessionId).mapResult { it.header?.toDomain() }

    override suspend fun runSessionWatch(sessionId: String): Outcome<ChatRunResult> =
        api.runSessionWatch(sessionId, EmptyBody).toRunResult()

    override fun events(sessionId: String?, after: Long): Flow<ChatEvent> =
        http.stream(Target.Control, StreamRequest(eventsPath(sessionId, after), EVENT_STREAM, instance = instance), ChatSseDecoder)

    private fun eventsPath(sessionId: String?, after: Long): String {
        val session = sessionId?.let { "&session=${java.net.URLEncoder.encode(it, Charsets.UTF_8.name())}" }.orEmpty()
        return "v1/chat/events?after=$after$session"
    }

    private companion object {
        const val EVENT_STREAM = "text/event-stream"
    }
}

internal object ChatSseDecoder : StreamDecoder<ChatEvent> {
    override suspend fun decode(source: BufferedSource, emit: suspend (ChatEvent) -> Unit) {
        val reader = ChatSseReader()
        generateSequence { source.readUtf8Line() }
            .forEach { line -> reader.line(line)?.let { emit(it) } }
    }
}
