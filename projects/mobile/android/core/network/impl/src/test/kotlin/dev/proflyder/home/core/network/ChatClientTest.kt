package dev.proflyder.home.core.network

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.ChatActionStyle
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.model.ChatCardReply
import dev.proflyder.home.core.model.ChatCardState
import dev.proflyder.home.core.model.ChatEvent
import dev.proflyder.home.core.model.ChatHeaderActionKind
import dev.proflyder.home.core.model.ChatHeaderKind
import dev.proflyder.home.core.model.ChatRunResult
import dev.proflyder.home.core.model.ChatSuggestion
import dev.proflyder.home.core.model.ChatKind
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatSessionPatch
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class ChatClientTest {
    private lateinit var server: MockWebServer

    @Before
    fun setUp() {
        server = MockWebServer().apply { start() }
    }

    @After
    fun tearDown() = server.shutdown()

    private class Store(config: ConnectionConfig) : ConnectionSettingsStore {
        override val config: StateFlow<ConnectionConfig> = MutableStateFlow(config)
        override val tokenStatus: StateFlow<TokenStatus> = MutableStateFlow(TokenStatus.AVAILABLE)
        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private fun endpoint(): ServerEndpoint =
        (ServerEndpoint.parse(server.url("/").toString().removeSuffix("/")) as EndpointParseResult.Valid).endpoint

    private fun client() = HttpChatClient(
        testHttp(Store(ConnectionConfig(endpoint = endpoint(), controlEndpoint = endpoint(), bearerToken = "tok-1"))),
    )

    private fun fixture(name: String): String =
        checkNotNull(javaClass.getResource("/fixtures/chat/$name.json")).readText()

    private fun sseFromFixture(): String {
        val items = Json.parseToJsonElement(fixture("events")) as JsonArray
        return items.joinToString(separator = "", prefix = ": keepalive\n\n") { frame(it.jsonObject) }
    }

    private fun frame(item: JsonObject): String =
        "event: ${item.getValue("event").jsonPrimitive.content}\ndata: ${item.getValue("data")}\n\n"

    @Test
    fun anInstanceClientOverridesTheSelectedAssistant() = runBlocking {
        val selected = SelectedAssistant().apply { set("personal") }
        val http = testHttp(
            Store(ConnectionConfig(controlEndpoint = endpoint(), bearerToken = "tok-1")),
            assistant = selected,
        )
        val work = HttpChatClients(http).forInstance("work")
        server.enqueue(MockResponse().setBody(fixture("page")))
        server.enqueue(MockResponse().setBody(sseFromFixture()))
        server.enqueue(MockResponse().setBody(fixture("page")))

        work.page("speaker", before = null, limit = 3)
        work.events("speaker", 0).toList()
        HttpChatClient(http).page("speaker", before = null, limit = 3)

        val sent = List(3) { server.takeRequest().getHeader(AssistantInstanceInterceptor.HEADER) }
        assertEquals(listOf("work", "work", "personal"), sent)
    }

    @Test
    fun pageMapsMessagesQuotesAndCursor() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("page")))
        val page = (client().page("home-app", before = null, limit = 3) as Outcome.Success).value
        val request = server.takeRequest()
        assertEquals("/v1/chat/messages?session=home-app&limit=3", request.path)
        assertEquals("Bearer tok-1", request.getHeader("Authorization"))
        assertTrue(page.hasMore)
        assertEquals(8L, page.cursor)
        assertEquals(listOf(2L, 3L, 4L), page.messages.map { it.seq })
        val question = page.messages[1]
        assertEquals(ChatRole.USER, question.role)
        assertEquals("c-2", question.clientId)
        assertEquals("m_0002", question.replyTo?.id)
        assertEquals(ChatRole.ASSISTANT, question.replyTo?.role)
        assertEquals(ChatStatus.DONE, page.messages[2].status)
        assertEquals(ChatKind.TEXT, page.messages[2].kind)
    }

    @Test
    fun sendPostsTheClientIdAndMapsThePendingReply() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("send")))
        val sent = (client().send(ChatSendRequest("home-app", "c-1", "Включи свет", replyTo = null)) as Outcome.Success).value
        val request = server.takeRequest()
        assertEquals("POST", request.method)
        assertEquals("/v1/chat/messages", request.path)
        val body = Json.parseToJsonElement(request.body.readUtf8()).jsonObject
        assertEquals("c-1", body.getValue("clientId").jsonPrimitive.content)
        assertEquals("home-app", body.getValue("sessionId").jsonPrimitive.content)
        assertEquals("Включи свет", sent.message.text)
        assertEquals("home-app", sent.message.sessionId)
        assertEquals(ChatStatus.PENDING, sent.reply.status)
        assertNull(sent.reply.errorKey)
        assertEquals(1_795_129_665_000L, sent.reply.createdAtMillis)
    }

    @Test
    fun errorsCarryTheResourceKey() = runBlocking {
        server.enqueue(MockResponse().setResponseCode(400).setBody(fixture("error")))
        val failure = (client().send(ChatSendRequest("home-app", "c-1", " ", replyTo = null)) as Outcome.Failure).failure
        assertEquals("chat_text_empty", (failure as RemoteFailure.Server).reason)
    }

    @Test
    fun retryPostsToTheMessage() = runBlocking {
        server.enqueue(MockResponse().setBody(Json.parseToJsonElement(fixture("send")).jsonObject.getValue("reply").toString()))
        val message = (client().retry("m_0002") as Outcome.Success).value
        assertEquals("/v1/chat/messages/m_0002/retry", server.takeRequest().path)
        assertEquals("m_0002", message.id)
    }

    @Test
    fun eventsParseTheServerStream() = runBlocking {
        server.enqueue(MockResponse().setHeader("Content-Type", "text/event-stream").setBody(sseFromFixture()))
        val events = client().events(sessionId = "home-app", after = 0).toList()
        assertEquals("/v1/chat/events?after=0&session=home-app", server.takeRequest().path)
        assertEquals(6, events.size)
        val deltas = events.filterIsInstance<ChatEvent.Delta>()
        assertEquals(listOf(0, 5), deltas.map { it.offset })
        assertEquals("Свет включён.", deltas.joinToString("") { it.text })
        val last = (events.last() as ChatEvent.Upsert).message
        assertEquals(ChatStatus.DONE, last.status)
        assertEquals("Свет **включён**.", last.text)
        assertFalse(events.first() is ChatEvent.Delta)
    }

    @Test
    fun uploadSendsRawBytesWithTheMimeAndName() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("attachment")))
        val attachment = (client().upload(byteArrayOf(1, 2, 3), "audio/wav", "voice.wav") as Outcome.Success).value
        val request = server.takeRequest()
        assertEquals("/v1/chat/attachments?name=voice.wav", request.path)
        assertEquals("audio/wav", request.getHeader("Content-Type"))
        assertEquals(3L, request.bodySize)
        assertEquals(ChatAttachmentKind.VOICE, attachment.kind)
        assertEquals(1000L, attachment.durationMs)
    }

    @Test
    fun aVoiceMessageCarriesItsAttachmentAndTranscript() = runBlocking {
        val voice = Json.parseToJsonElement(fixture("voice")).toString()
        server.enqueue(MockResponse().setBody(voice))
        val message = (client().retry("m_0002") as Outcome.Success).value
        assertEquals(ChatKind.VOICE, message.kind)
        assertEquals("включи свет в гостиной", message.transcript)
        assertEquals("f_0001", message.attachments.single().id)
    }

    @Test
    fun aCardMapsItsFieldsAndIgnoresUnknownOnes() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("card_action")))
        val message = (client().act("m_1", "reply-edit", "Later.") as Outcome.Success).value
        val request = server.takeRequest()
        assertEquals("/v1/chat/messages/m_1/actions/reply-edit", request.path)
        assertEquals("POST", request.method)
        assertEquals("Later.", Json.parseToJsonElement(request.body.readUtf8()).jsonObject.getValue("text").jsonPrimitive.content)
        val card = checkNotNull(message.card)
        assertEquals("Item a", card.title)
        assertEquals("Needs an answer", card.meta)
        assertEquals(listOf("reply-send", "reply-skip", "future"), card.actions.map { it.id })
        assertEquals(
            listOf(ChatActionStyle.PRIMARY, ChatActionStyle.DANGER, ChatActionStyle.SECONDARY),
            card.actions.map { it.style },
        )
        assertEquals("Send it?", card.actions[0].confirm)
        assertEquals(ChatCardReply("#support", "Tomorrow."), card.reply)
        assertEquals(ChatCardState.EXPIRED, card.state)
        assertEquals("Gone", card.stateNote)
        assertEquals(listOf("https://example.org/1"), card.links.map { it.url })
    }

    @Test
    fun anActionWithoutTextSendsAnEmptyBody() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("plain_action")))
        val message = (client().act("m_2", "reply-skip") as Outcome.Success).value
        assertEquals("{}", server.takeRequest().body.readUtf8())
        assertNull(message.card)
    }

    @Test
    fun anAlertCardCarriesItsStructuredFields() = runBlocking {
        server.enqueue(MockResponse().setBody(Json.parseToJsonElement(fixture("alert")).toString()))
        val message = (client().retry("m_0001") as Outcome.Success).value
        val alert = checkNotNull(message.alert)
        assertEquals(ChatKind.ALERT, message.kind)
        assertEquals(ChatRole.SYSTEM, message.role)
        assertTrue(alert.resolved)
        assertEquals("scheduler-7d9", alert.target)
        assertEquals(1_795_163_400_000L, alert.endsAtMillis)
        assertTrue(message.text.contains("a1b2c3d4e5f6"))
    }

    @Test
    fun downloadReturnsTheBytes() = runBlocking {
        server.enqueue(MockResponse().setHeader("Content-Type", "image/jpeg").setBody(okio.Buffer().write(byteArrayOf(9, 8, 7))))
        val bytes = (client().download("f_1") as Outcome.Success).value
        assertEquals("/v1/chat/attachments/f_1", server.takeRequest().path)
        assertEquals(listOf<Byte>(9, 8, 7), bytes.toList())
    }

    @Test
    fun unauthorizedEventsFail() = runBlocking {
        server.enqueue(MockResponse().setResponseCode(401))
        val result = runCatching { client().events(sessionId = "home-app", after = 0).toList() }
        assertTrue(result.exceptionOrNull() is StreamUnauthorizedException)
    }

    @Test
    fun sessionsAreListedCreatedPatchedAndDeleted() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("sessions")))
        server.enqueue(MockResponse().setBody(fixture("session")))
        server.enqueue(MockResponse().setBody(fixture("session")))
        server.enqueue(MockResponse().setBody(fixture("session_deleted")))
        server.enqueue(MockResponse().setBody(Json.parseToJsonElement(fixture("send")).jsonObject.getValue("reply").toString()))
        val client = client()
        val listed = (client.sessions(archived = true) as Outcome.Success).value
        assertEquals("/v1/chat/sessions?archived=true", server.takeRequest().path)
        assertEquals(listOf("s_1", "home-app"), listed.map { it.id })
        assertEquals("Готово.", listed[0].preview?.text)
        assertEquals(ChatRole.ASSISTANT, listed[0].preview?.role)
        assertNull(listed[1].title)
        assertTrue(client.createSession(null) is Outcome.Success)
        assertTrue(Json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject.isEmpty())
        client.patchSession("s_1", ChatSessionPatch(pinned = true))
        val patch = server.takeRequest()
        assertEquals("PATCH", patch.method)
        val patched = Json.parseToJsonElement(patch.body.readUtf8()).jsonObject
        assertEquals(setOf("pinned"), patched.keys)
        assertTrue(client.deleteSession("s_1") is Outcome.Success)
        assertEquals("DELETE", server.takeRequest().method)
        assertTrue(client.stop("m_0002") is Outcome.Success)
        assertEquals("/v1/chat/messages/m_0002/stop", server.takeRequest().path)
    }

    @Test
    fun toolAndSessionEventsAreDecoded() {
        val reader = ChatSseReader()
        val items = Json.parseToJsonElement(fixture("session_events")) as JsonArray
        val events = items.flatMap { frame(it.jsonObject).split("\n") }.mapNotNull(reader::line)
        assertEquals(listOf(ChatEvent.Tool("m_2", "ha_call", false), ChatEvent.SessionRemoved("s_1")), events)
    }

    @Test
    fun commandsMapOptionsAndSkipNamelessEntries() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("commands")))
        val commands = (client().commands("watch-inbox") as Outcome.Success).value
        assertEquals("/v1/chat/sessions/watch-inbox/commands", server.takeRequest().path)
        assertEquals(listOf("run", "sync"), commands.map { it.name })
        assertEquals("[наблюдение]", commands[0].args)
        assertEquals(listOf("inbox"), commands[0].options.map { it.value })
        assertEquals(1_800_000_000_000L, commands[0].options[0].nextRunMillis)
        assertFalse(commands[1].takesArgs)
    }

    @Test
    fun anOldServerWithoutTheCommandEndpointFails() = runBlocking {
        server.enqueue(MockResponse().setResponseCode(404))
        assertTrue(client().commands("main") is Outcome.Failure)
        server.enqueue(MockResponse().setResponseCode(404))
        assertTrue(client().header("main") is Outcome.Failure)
    }

    @Test
    fun theHeaderMapsWatchStateAndAnEmptyBodyMeansNoHeader() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("header")))
        server.enqueue(MockResponse().setBody("{}"))
        val header = checkNotNull((client().header("watch-inbox") as Outcome.Success).value)
        assertEquals("/v1/chat/sessions/watch-inbox/header", server.takeRequest().path)
        assertEquals(ChatHeaderKind.WATCH, header.kind)
        assertEquals("таймаут", header.lastError)
        assertEquals(1_800_000_000_000L, header.nextRunMillis)
        assertEquals(ChatHeaderActionKind.RUN, header.actions.single().kind)
        assertEquals("inbox", header.actions.single().watchId)
        assertNull((client().header("main") as Outcome.Success).value)
    }

    @Test
    fun runNowMapsAcceptedAndConflict() = runBlocking {
        server.enqueue(MockResponse().setResponseCode(202).setBody(fixture("run_started")))
        server.enqueue(MockResponse().setResponseCode(409).setBody(fixture("run_busy")))
        server.enqueue(MockResponse().setResponseCode(404).setBody(fixture("error")))
        assertEquals(Outcome.Success(ChatRunResult.STARTED), client().runSessionWatch("watch-inbox"))
        val run = server.takeRequest()
        assertEquals("/v1/chat/sessions/watch-inbox/run", run.path)
        assertEquals("POST", run.method)
        assertEquals(Outcome.Success(ChatRunResult.BUSY), client().runSessionWatch("watch-inbox"))
        assertTrue(client().runSessionWatch("main") is Outcome.Failure)
    }

    @Test
    fun suggestionsFallBackToTheirTextAndDropEmptyOnes() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("suggested")))
        val message = (client().retry("m_9") as Outcome.Success).value
        assertEquals(
            listOf(ChatSuggestion("Показать ещё", "Покажи ещё"), ChatSuggestion("/run inbox", "/run inbox")),
            message.suggestions,
        )
    }

    @Test
    fun headerEventsAreDecodedAndUnknownEventsIgnored() {
        val reader = ChatSseReader()
        val items = Json.parseToJsonElement(fixture("header_events")) as JsonArray
        val events = items.flatMap { frame(it.jsonObject).split("\n") }.mapNotNull(reader::line)
        val header = (events.single() as ChatEvent.HeaderChanged).header
        assertEquals(ChatHeaderKind.TRACKS, header.kind)
        assertTrue(header.running)
        assertEquals(2, header.counts.single().count)
        assertEquals(listOf(ChatHeaderActionKind.SYNC, ChatHeaderActionKind.OTHER), header.actions.map { it.kind })
    }
}
