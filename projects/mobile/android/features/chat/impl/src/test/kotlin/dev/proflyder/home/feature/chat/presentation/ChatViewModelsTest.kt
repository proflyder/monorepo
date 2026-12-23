package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.ChatEvent as WireEvent
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatSessionPatch
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.data.AttachmentSource
import dev.proflyder.home.feature.chat.data.ChatClock
import dev.proflyder.home.feature.chat.data.ChatMedia
import dev.proflyder.home.feature.chat.data.FakeChatClient
import dev.proflyder.home.feature.chat.data.ConversationKey
import dev.proflyder.home.feature.chat.data.everywhere
import dev.proflyder.home.feature.chat.data.LIVE_STOP_MILLIS
import dev.proflyder.home.feature.chat.data.LiveChatRepository
import dev.proflyder.home.feature.chat.data.LiveChatSessionsRepository
import dev.proflyder.home.feature.chat.data.MemoryOutboxStore
import dev.proflyder.home.feature.chat.data.SessionAction
import dev.proflyder.home.feature.chat.data.SessionActions
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsEvent
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsIntent
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsViewModel
import dev.proflyder.home.feature.chat.presentation.sessions.SessionRow
import dev.proflyder.home.feature.chat.presentation.sessions.SessionRows
import dev.proflyder.home.feature.chat.presentation.sessions.listStatus
import dev.proflyder.home.feature.chat.presentation.search.ChatSearch
import dev.proflyder.home.feature.chat.presentation.sessions.ChatPagerIntent
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsPage
import dev.proflyder.home.feature.chat.presentation.sessions.ChatSessionsPagerViewModel
import androidx.lifecycle.ViewModelStore
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantInstance
import kotlinx.coroutines.CompletableDeferred
import java.time.ZoneOffset
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onCompletion
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ChatViewModelsTest {
    private val client = FakeChatClient().apply {
        sessions = ChatFixtures.sessions.toMutableList()
        events = flow { awaitCancellation() }
    }
    private val forgotten = mutableListOf<String>()

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun TestScope.lifetime(): CoroutineScope =
        CoroutineScope(backgroundScope.coroutineContext + UnconfinedTestDispatcher(testScheduler))

    private val switch = FakeAssistantSwitch()

    private val search = ChatSearch()

    private fun TestScope.sessionsRepository() =
        LiveChatSessionsRepository(client.everywhere(), lifetime(), switch.choice.map { it.selectedId }, currentInstance = { switch.choice.value.selectedId })

    private fun TestScope.listModel(
        archived: Boolean = false,
        instance: String? = switch.choice.value.selectedId,
        repository: LiveChatSessionsRepository = sessionsRepository(),
    ): ChatSessionsViewModel = ChatSessionsViewModel(
        repository,
        SessionActions(repository) { forgotten += it.sessionId },
        search.query,
        ChatSessionsPage(archived, instance),
    ).also { model -> backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { model.state.collect { } } }

    @Test
    fun theListStreamStopsWithTheScreenAndCatchesUpWhenItReturns() = runTest {
        val repository = sessionsRepository()
        val model = ChatSessionsViewModel(repository, SessionActions(repository) { }, search.query, ChatSessionsPage(false, null))
        val closed = mutableListOf<Unit>()
        client.events = flow<WireEvent> { awaitCancellation() }.onCompletion { closed += Unit }
        val screen = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        assertEquals(5, model.state.value.sessions.size)
        screen.cancel()
        advanceTimeBy(2 * LIVE_STOP_MILLIS + 1)
        assertEquals(1, closed.size)
        client.sessions.removeAll { it.id == "s_trip" }
        backgroundScope.launch { model.state.collect { } }
        advanceTimeBy(1_000)
        assertEquals(4, model.state.value.sessions.size)
    }

    @Test
    fun aReconnectLoadsWhatTheStreamMissed() = runTest {
        var connections = 0
        client.events = flow {
            if (connections++ > 0) awaitCancellation()
            client.sessions.removeAll { it.id == "s_trip" }
            throw java.io.IOException("dropped")
        }
        val model = listModel()
        advanceTimeBy(5_000)
        assertEquals(2, connections)
        assertEquals(4, model.state.value.sessions.size)
    }

    @Test
    fun eachAssistantPageKeepsItsOwnListAndLoadsWhenSelected() = runTest {
        switch.choice.value = ChatFixtures.assistants
        val repository = sessionsRepository()
        val personal = listModel(instance = "personal", repository = repository)
        val work = listModel(instance = "work", repository = repository)
        backgroundScope.launch { personal.state.collect {} }
        backgroundScope.launch { work.state.collect {} }
        advanceUntilIdle()
        assertEquals(5, personal.state.value.sessions.size)
        assertEquals(false, work.state.value.loaded)
        client.sessions = mutableListOf(ChatFixtures.sessions.first())
        switch.select("work")
        advanceUntilIdle()
        assertEquals(listOf("home-app"), work.state.value.sessions.map { it.id })
        assertEquals(5, personal.state.value.sessions.size)
    }

    @Test
    fun thePagerFollowsTheAssistantChoiceAndHidesTabsForOneAssistant() = runTest {
        val pager = ChatSessionsPagerViewModel(switch, sessionsRepository())
        assertEquals(1, switch.refreshes)
        assertEquals(listOf<String?>(null), pager.state.value.pages)
        assertEquals(emptyList<String>(), pager.state.value.tabs)
        switch.choice.value = ChatFixtures.assistants
        assertEquals(listOf<String?>("personal", "work"), pager.state.value.pages)
        assertEquals(listOf("Личный", "Рабочий"), pager.state.value.tabs)
        pager.dispatch(ChatPagerIntent.Select(1))
        assertEquals("work", switch.choice.value.selectedId)
        assertEquals(1, pager.state.value.selectedIndex)
        switch.choice.value = AssistantChoice(listOf(AssistantInstance("personal", "Личный")), "personal")
        assertEquals(emptyList<String>(), pager.state.value.tabs)
    }

    @Test
    fun pullToRefreshStopsWhenTheListDidNotChange() = runTest {
        val model = listModel()
        advanceUntilIdle()
        val before = listStatus(model.state.value)
        val gate = CompletableDeferred<Unit>()
        client.sessionGate = gate
        model.dispatch(ChatSessionsIntent.Refresh)
        assertTrue(model.state.value.refreshing)
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals("the derived list status does not change, so it cannot stop the spinner", before, listStatus(model.state.value))
        assertEquals(false, model.state.value.refreshing)
    }

    @Test
    fun pullToRefreshStopsAndReportsAFailure() = runTest {
        val model = listModel()
        advanceUntilIdle()
        client.sessionFailure = RemoteFailure.Timeout
        val failure = backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
            assertEquals(ChatSessionsEvent.Failure(RemoteFailure.Timeout), model.events.first())
        }
        model.dispatch(ChatSessionsIntent.Refresh)
        advanceUntilIdle()
        assertEquals(false, model.state.value.refreshing)
        assertTrue(failure.isCompleted)
    }

    @Test
    fun pullToRefreshStopsWhenTheRequestThrows() = runTest {
        val model = listModel()
        advanceUntilIdle()
        client.sessionError = IllegalStateException("boom")
        model.dispatch(ChatSessionsIntent.Refresh)
        advanceUntilIdle()
        assertEquals(false, model.state.value.refreshing)
    }

    @Test
    fun overlappingRefreshesShareOneRequestAndBothStop() = runTest {
        val model = listModel()
        advanceUntilIdle()
        val gate = CompletableDeferred<Unit>()
        client.sessionGate = gate
        val before = client.sessionRequests
        model.dispatch(ChatSessionsIntent.Refresh)
        model.dispatch(ChatSessionsIntent.Refresh)
        assertTrue(model.state.value.refreshing)
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(2, client.sessionRequests - before)
        assertEquals(false, model.state.value.refreshing)
    }

    @Test
    fun pullToRefreshStopsWhenTheScreenGoesAway() = runTest {
        val store = ViewModelStore()
        val model = listModel()
        store.put("list", model)
        advanceUntilIdle()
        client.sessionGate = CompletableDeferred()
        model.dispatch(ChatSessionsIntent.Refresh)
        assertTrue(model.state.value.refreshing)
        store.clear()
        advanceUntilIdle()
        assertEquals(false, model.state.value.refreshing)
    }

    @Test
    fun theListShowsActiveSessionsPinnedFirstThenNewestWithAnArchiveRow() = runTest {
        val model = listModel()
        advanceUntilIdle()
        val state = model.state.value
        assertEquals(listOf("home-app", "s_trip", "s_k3s", "s_shop", "s_new"), state.sessions.map { it.id })
        assertEquals(1, state.archivedCount)
        val rows = SessionRows.build(state)
        assertEquals(SessionRow.Archive(1), rows.first())
        assertNull(listStatus(state).emptyText)
    }

    @Test
    fun searchFiltersByTitleAndPreviewAndHidesTheArchiveRow() = runTest {
        val model = listModel()
        advanceUntilIdle()
        search.attachOwner()
        search.open()
        search.type("гор")
        assertEquals(listOf("s_trip"), model.state.value.visible.map { it.id })
        assertTrue(SessionRows.build(model.state.value).none { it is SessionRow.Archive })
        search.type("нет такого")
        assertEquals(dev.proflyder.home.feature.chat.impl.R.string.chat_session_nothing_found, listStatus(model.state.value).emptyText)
    }

    @Test
    fun theArchiveScreenListsOnlyArchivedSessions() = runTest {
        val model = listModel(archived = true)
        advanceUntilIdle()
        assertEquals(listOf("s_old"), model.state.value.sessions.map { it.id })
        assertTrue(SessionRows.build(model.state.value).all { it is SessionRow.Item })
    }

    @Test
    fun theSpeakerSessionStaysOnTopOfTheList() = runTest {
        client.sessions = (ChatFixtures.sessions + ChatFixtures.speaker).toMutableList()
        val model = listModel()
        backgroundScope.launch { model.state.collect {} }
        advanceUntilIdle()
        assertEquals("speaker", model.state.value.sessions.first().id)
        assertTrue(model.state.value.sessions.first().speaker)
    }

    @Test
    fun theAlertsSessionStaysRightUnderTheSpeaker() = runTest {
        val pinned = ChatFixtures.session("s_pinned", "Закреплённый", pinned = true, updatedAt = ChatFixtures.NOON + 86_400_000L)
        client.sessions = (ChatFixtures.sessions + pinned + ChatFixtures.alerts + ChatFixtures.speaker).toMutableList()
        val model = listModel()
        backgroundScope.launch { model.state.collect {} }
        advanceUntilIdle()
        val ids = model.state.value.sessions.map { it.id }
        assertEquals(listOf("speaker", "alerts", "s_pinned"), ids.take(3))
        val rows = SessionRows.build(model.state.value).filterIsInstance<SessionRow.Item>().map { it.session.id }
        assertEquals(listOf("speaker", "alerts"), rows.take(2))
    }

    @Test
    fun creatingASessionOpensIt() = runTest {
        val model = ChatSessionsPagerViewModel(switch, sessionsRepository())
        advanceUntilIdle()
        val opened = backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { assertEquals(ChatSessionsEvent.Open("s_new"), model.events.first()) }
        model.dispatch(ChatPagerIntent.Create)
        advanceUntilIdle()
        assertTrue(opened.isCompleted)
        assertEquals(false, model.state.value.creating)
    }

    @Test
    fun sessionActionsPatchTheServerAndReorderTheList() = runTest {
        val model = listModel()
        advanceUntilIdle()
        model.dispatch(ChatSessionsIntent.Act(SessionAction.Pin("s_shop", pinned = true)))
        model.dispatch(ChatSessionsIntent.Act(SessionAction.Rename("s_new", "  Идеи  ")))
        model.dispatch(ChatSessionsIntent.Act(SessionAction.Archive("s_trip", archived = true)))
        model.dispatch(ChatSessionsIntent.Act(SessionAction.Delete("s_k3s")))
        advanceUntilIdle()
        assertEquals(
            listOf(
                "s_shop" to ChatSessionPatch(pinned = true),
                "s_new" to ChatSessionPatch(title = "Идеи"),
                "s_trip" to ChatSessionPatch(archived = true),
            ),
            client.patches,
        )
        assertEquals(listOf("s_k3s"), client.deleted)
        assertEquals(listOf("s_k3s"), forgotten)
        val state = model.state.value
        assertEquals(listOf("home-app", "s_shop", "s_new"), state.sessions.map { it.id })
        assertEquals("Идеи", state.sessions.last().title)
        assertEquals(2, state.archivedCount)
    }

    @Test
    fun aFailedLoadIsShownUntilSessionsArrive() = runTest {
        client.sessionFailure = RemoteFailure.Timeout
        val model = listModel()
        advanceUntilIdle()
        assertEquals(RemoteFailure.Timeout, listStatus(model.state.value).failure)
    }

    private fun TestScope.conversation(sessionId: String = "s_k3s", now: Long = ChatFixtures.NOON, media: ChatMedia = NoMedia): ChatViewModel {
        val sessions = sessionsRepository()
        val repository = LiveChatRepository(sessionId, client, MemoryOutboxStore(), lifetime(), OpenGate)
            .apply { clock = ChatClock(io = UnconfinedTestDispatcher(testScheduler)) }
        val sources = ConversationSources(ConversationKey(null, sessionId), repository, sessions, SessionActions(sessions) { forgotten += it.sessionId })
        return ChatViewModel(sources, media, SilentCapture, SilentPlayer, zone = { ZoneOffset.ofHours(5) }, now = { now })
    }

    @Test
    fun theConversationShowsItsSessionTitleToolAndStopsTheReply() = runTest {
        val streaming = ChatFixtures.message("a20", 20, ChatRole.ASSISTANT, "Смотрю", status = ChatStatus.STREAMING)
        client.page = dev.proflyder.home.core.model.Outcome.Success(dev.proflyder.home.core.model.ChatPage(listOf(streaming), false, 20))
        client.events = flow {
            emit(WireEvent.Tool("a20", "kubernetes_logs", done = false))
            awaitCancellation()
        }
        val model = conversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val state = model.state.value
        assertEquals("Почему падает scheduler", state.session?.title)
        assertEquals("kubernetes_logs", state.activeTool)
        assertEquals("a20", state.stoppableReplyId)
        assertEquals(listOf("s_k3s"), client.pagedSessions.distinct())
        model.dispatch(ChatIntent.Stop)
        advanceUntilIdle()
        assertEquals(listOf("a20"), client.stopped)
        assertNull(model.state.value.stoppableReplyId)
        watcher.cancel()
    }

    private fun TestScope.cardConversation(): ChatViewModel {
        client.page = dev.proflyder.home.core.model.Outcome.Success(
            dev.proflyder.home.core.model.ChatPage(
                listOf(
                    ChatFixtures.card("r1", 21, ChatFixtures.replyCard),
                    ChatFixtures.card("d1", 22, ChatFixtures.doneCard),
                    ChatFixtures.card("w1", 23, ChatFixtures.workerChoicesCard),
                    ChatFixtures.card("w2", 24, ChatFixtures.workerAskingCard),
                ),
                false,
                22,
            ),
        )
        return conversation()
    }

    private fun ChatViewModel.card(id: String): ChatItem.Card =
        state.value.items.filterIsInstance<ChatItem.Card>().first { it.messageId == id }

    @Test
    fun aCardActionCallsTheServerShowsProgressAndAppliesTheResult() = runTest {
        val gate = CompletableDeferred<Unit>()
        val settled = ChatFixtures.card(
            "r1",
            21,
            ChatFixtures.replyCard.copy(actions = emptyList(), state = dev.proflyder.home.core.model.ChatCardState.DONE, stateNote = "Ответ не отправляется."),
        ).copy(version = 50)
        client.actResult = { _, _, _ -> gate.await().let { dev.proflyder.home.core.model.Outcome.Success(settled) } }
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val card = model.card("r1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "reply-skip" }))
        advanceUntilIdle()
        assertTrue(model.card("r1").pending)
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "reply-skip" }))
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf(Triple("r1", "reply-skip", null as String?)), client.acted)
        val after = model.card("r1")
        assertEquals(false, after.pending)
        assertEquals("Ответ не отправляется.", after.card.stateNote)
        assertEquals(false, after.enabled)
        watcher.cancel()
    }

    @Test
    fun aSettledCardIgnoresPresses() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val done = model.card("d1")
        model.dispatch(ChatIntent.CardAction(done, done.card.actions.first()))
        advanceUntilIdle()
        assertTrue(client.acted.isEmpty())
        watcher.cancel()
    }

    @Test
    fun editingAReplyPrefillsTheComposerAndSendsTheNewTextToTheAction() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val card = model.card("r1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "reply-edit" }))
        val editing = model.state.value
        assertEquals("Исправление выйдет завтра утром.", editing.draft)
        assertEquals("r1", editing.replyTo?.id)
        assertEquals("Исправление выйдет завтра утром.", editing.replyTo?.text)
        assertEquals(CardEdit("r1", "reply-edit"), editing.editing)
        model.dispatch(ChatIntent.InputChanged("  Выйдет в понедельник.  "))
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertEquals(listOf(Triple("r1", "reply-edit", "Выйдет в понедельник." as String?)), client.acted)
        assertTrue("an edit is not a chat message", client.sentIds.isEmpty())
        assertNull(model.state.value.editing)
        assertNull(model.state.value.replyTo)
        assertEquals("", model.state.value.draft)
        watcher.cancel()
    }

    @Test
    fun aWorkerCommentQuotesTheCardAndSendsTheTextToTheAction() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val card = model.card("w1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "track-worker-comment" }))
        val commenting = model.state.value
        assertEquals("", commenting.draft)
        assertEquals("w1", commenting.replyTo?.id)
        assertEquals(ChatFixtures.workerChoicesCard.title, commenting.replyTo?.text)
        assertEquals(CardEdit("w1", "track-worker-comment"), commenting.editing)
        assertTrue(client.acted.isEmpty())
        model.dispatch(ChatIntent.InputChanged(" Начни с логов "))
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertEquals(listOf(Triple("w1", "track-worker-comment", "Начни с логов" as String?)), client.acted)
        assertTrue(client.sentIds.isEmpty())
        assertNull(model.state.value.editing)
        watcher.cancel()
    }

    @Test
    fun aWorkerAnswerGoesToTheAnswerAction() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val card = model.card("w2")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "track-worker-answer" }))
        assertEquals(CardEdit("w2", "track-worker-answer"), model.state.value.editing)
        model.dispatch(ChatIntent.InputChanged("Чинить вперёд"))
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertEquals(listOf(Triple("w2", "track-worker-answer", "Чинить вперёд" as String?)), client.acted)
        watcher.cancel()
    }

    @Test
    fun cancellingTheReplyBarDropsTheEdit() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val card = model.card("r1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "reply-edit" }))
        model.dispatch(ChatIntent.CancelReply)
        assertEquals("", model.state.value.draft)
        model.dispatch(ChatIntent.InputChanged("обычное сообщение"))
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertTrue(client.acted.isEmpty())
        assertEquals(1, client.sentIds.size)
        watcher.cancel()
    }

    @Test
    fun aFailedCardReplyKeepsItsTextAndASuccessfulOneBringsTheDraftBack() = runTest {
        client.actResult = { _, _, _ -> Outcome.Failure(RemoteFailure.Timeout) }
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        model.dispatch(ChatIntent.InputChanged("черновик"))
        val card = model.card("w1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "track-worker-comment" }))
        assertEquals(false, model.state.value.canSend)
        model.dispatch(ChatIntent.InputChanged("Начни с логов"))
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertEquals("Начни с логов", model.state.value.draft)
        assertEquals(CardEdit("w1", "track-worker-comment"), model.state.value.editing)
        client.actResult = { _, _, _ -> Outcome.Success(ChatFixtures.card("w1", 23, ChatFixtures.workerChoicesCard)) }
        model.dispatch(ChatIntent.Send)
        advanceUntilIdle()
        assertEquals("черновик", model.state.value.draft)
        assertNull(model.state.value.editing)
        watcher.cancel()
    }

    @Test
    fun cancellingACardReplyRestoresTheUnsentDraft() = runTest {
        val model = cardConversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        model.dispatch(ChatIntent.InputChanged("черновик"))
        val card = model.card("r1")
        model.dispatch(ChatIntent.CardAction(card, card.card.actions.first { it.id == "reply-edit" }))
        model.dispatch(ChatIntent.CancelReply)
        assertEquals("черновик", model.state.value.draft)
        assertNull(model.state.value.replyTo)
        watcher.cancel()
    }

    @Test
    fun thePaletteLoadsAgainAfterAFailedRequest() = runTest {
        client.commands = Outcome.Failure(RemoteFailure.Timeout)
        val model = conversation()
        model.dispatch(ChatIntent.InputChanged("/"))
        advanceUntilIdle()
        client.commands = Outcome.Success(ChatFixtures.commands)
        model.dispatch(ChatIntent.InputChanged("/s"))
        advanceUntilIdle()
        assertEquals(listOf("/sync"), model.state.value.palette.map { it.title })
    }

    @Test
    fun aFifthAttachmentIsRefusedAndTheFirstFourStay() = runTest {
        val media = PreparedMedia()
        val model = conversation(media = media)
        val events = mutableListOf<ChatEvent>()
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { model.events.collect { events += it } }
        repeat(5) { model.dispatch(ChatIntent.AttachImage(AttachmentSource("p$it"))) }
        advanceUntilIdle()
        assertEquals(listOf("p0", "p1", "p2", "p3"), model.state.value.pending.map { it.path })
        assertEquals(listOf<ChatEvent>(ChatEvent.Rejected("chat_too_many_attachments")), events)
        assertEquals(listOf("p4"), media.discarded)
    }

    @Test
    fun deletingTheOpenSessionClosesTheConversation() = runTest {
        val model = conversation()
        val closed = backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { assertEquals(ChatEvent.Closed, model.events.first()) }
        model.dispatch(ChatIntent.Act(SessionAction.Delete("s_k3s")))
        advanceUntilIdle()
        assertTrue(closed.isCompleted)
        assertEquals(listOf("s_k3s"), client.deleted)
    }

    @Test
    fun typingASlashOpensThePaletteAndFiltersAsYouType() = runTest {
        client.commands = dev.proflyder.home.core.model.Outcome.Success(ChatFixtures.commands)
        val model = conversation()
        model.dispatch(ChatIntent.InputChanged("/"))
        advanceUntilIdle()
        assertEquals(listOf("/run [наблюдение]", "/sync", "/new", "/chats"), model.state.value.palette.map { it.title })
        model.dispatch(ChatIntent.InputChanged("/s"))
        assertEquals(listOf("/sync"), model.state.value.palette.map { it.title })
        model.dispatch(ChatIntent.InputChanged("/run "))
        assertEquals(listOf("/run inbox", "/run digest"), model.state.value.palette.map { it.title })
        assertEquals(RunMoment.Today(java.time.LocalTime.of(6, 7)), model.state.value.palette[0].nextRun)
        model.dispatch(ChatIntent.InputChanged("/run дай"))
        assertEquals(listOf("/run digest"), model.state.value.palette.map { it.title })
        model.dispatch(ChatIntent.InputChanged("привет /run"))
        assertTrue(model.state.value.palette.isEmpty())
    }

    @Test
    fun pickingACommandFillsOrSendsIt() = runTest {
        client.commands = dev.proflyder.home.core.model.Outcome.Success(ChatFixtures.commands)
        val model = conversation()
        val watcher = backgroundScope.launch { model.state.collect { } }
        model.dispatch(ChatIntent.InputChanged("/"))
        advanceUntilIdle()
        model.dispatch(ChatIntent.PickCommand(model.state.value.palette.first { it.title.startsWith("/run") }))
        assertEquals("/run ", model.state.value.draft)
        assertEquals(2, model.state.value.palette.size)
        model.dispatch(ChatIntent.PickCommand(model.state.value.palette.first()))
        advanceUntilIdle()
        assertEquals("", model.state.value.draft)
        assertTrue(model.state.value.palette.isEmpty())
        assertEquals(1, client.sentIds.size)
        model.dispatch(ChatIntent.InputChanged("/sy"))
        model.dispatch(ChatIntent.PickCommand(model.state.value.palette.single()))
        advanceUntilIdle()
        assertEquals(2, client.sentIds.size)
        watcher.cancel()
    }

    @Test
    fun localCommandsOpenANewChatOrTheList() = runTest {
        client.commands = dev.proflyder.home.core.model.Outcome.Success(ChatFixtures.commands)
        val model = conversation()
        val events = mutableListOf<ChatEvent>()
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { model.events.collect { events += it } }
        model.dispatch(ChatIntent.InputChanged("/n"))
        advanceUntilIdle()
        model.dispatch(ChatIntent.PickCommand(model.state.value.palette.single()))
        advanceUntilIdle()
        model.dispatch(ChatIntent.InputChanged("/chats"))
        model.dispatch(ChatIntent.PickCommand(model.state.value.palette.single()))
        advanceUntilIdle()
        assertEquals(listOf(ChatEvent.Open("s_new"), ChatEvent.ShowSessions), events)
        assertTrue(client.sentIds.isEmpty())
    }

    @Test
    fun anOldServerWithoutCommandsShowsNoPaletteAndNoError() = runTest {
        val model = conversation()
        val events = mutableListOf<ChatEvent>()
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { model.events.collect { events += it } }
        model.dispatch(ChatIntent.InputChanged("/"))
        advanceUntilIdle()
        assertTrue(model.state.value.palette.isEmpty())
        assertNull(model.state.value.header)
        assertTrue(events.isEmpty())
    }

    @Test
    fun theWatchHeaderRunsNowAndReportsABusyWatch() = runTest {
        client.header = dev.proflyder.home.core.model.Outcome.Success(ChatFixtures.watchHeader())
        client.events = flow {
            emit(WireEvent.HeaderChanged(ChatFixtures.watchHeader(running = true)))
            awaitCancellation()
        }
        val model = conversation("watch-inbox")
        val events = mutableListOf<ChatEvent>()
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { model.events.collect { events += it } }
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val header = checkNotNull(model.state.value.header)
        assertEquals(HeaderState.Running, header.state)
        assertEquals(false, header.actionEnabled)
        client.runResult = dev.proflyder.home.core.model.Outcome.Success(dev.proflyder.home.core.model.ChatRunResult.BUSY)
        model.dispatch(ChatIntent.HeaderAction(checkNotNull(header.action)))
        advanceUntilIdle()
        assertEquals(listOf("watch-inbox"), client.runs)
        assertEquals(listOf<ChatEvent>(ChatEvent.WatchBusy), events)
        assertTrue(client.sentIds.isEmpty())
        watcher.cancel()
    }

    @Test
    fun theTracksHeaderSyncsAndSuggestionsSendTheirText() = runTest {
        client.header = dev.proflyder.home.core.model.Outcome.Success(ChatFixtures.tracksHeader)
        val model = conversation("tracks")
        val watcher = backgroundScope.launch { model.state.collect { } }
        advanceUntilIdle()
        val header = checkNotNull(model.state.value.header)
        assertEquals(listOf(4, 8, 4), header.counts.map { it.count })
        model.dispatch(ChatIntent.HeaderAction(checkNotNull(header.action)))
        model.dispatch(ChatIntent.Suggest(ChatFixtures.suggestions.first()))
        advanceUntilIdle()
        assertEquals(2, client.sentIds.size)
        assertTrue(client.runs.isEmpty())
        watcher.cancel()
    }
}
