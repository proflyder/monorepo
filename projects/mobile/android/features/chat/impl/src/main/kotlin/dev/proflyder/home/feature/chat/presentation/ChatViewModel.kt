package dev.proflyder.home.feature.chat.presentation

import android.graphics.Bitmap
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.ChatCardAction
import dev.proflyder.home.core.model.ChatCommand
import dev.proflyder.home.core.model.ChatHeaderAction
import dev.proflyder.home.core.model.ChatHeaderActionKind
import dev.proflyder.home.core.model.ChatRunResult
import dev.proflyder.home.core.model.ChatSuggestion
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.presentation.StateViewModel
import androidx.lifecycle.SavedStateHandle
import dev.proflyder.home.core.model.ChatSession
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.ui.SavedStateViewModelFactory
import dev.proflyder.home.feature.chat.ChatConversationDestination
import dev.proflyder.home.feature.chat.ChatRoute
import dev.proflyder.home.feature.chat.data.ChatSessionsRepository
import dev.proflyder.home.feature.chat.data.SessionAction
import dev.proflyder.home.feature.chat.data.SessionActions
import dev.proflyder.home.feature.chat.data.ConversationKey
import dev.proflyder.home.feature.chat.data.AttachmentSource
import dev.proflyder.home.feature.chat.data.AudioVoiceRecorder
import dev.proflyder.home.feature.chat.data.ChatComponents
import dev.proflyder.home.feature.chat.data.ChatMedia
import dev.proflyder.home.feature.chat.data.ChatRepository
import dev.proflyder.home.feature.chat.data.ChatTimeline
import dev.proflyder.home.feature.chat.data.LocalAttachment
import dev.proflyder.home.feature.chat.data.MediaRef
import dev.proflyder.home.feature.chat.data.Prepared
import dev.proflyder.home.feature.chat.data.REJECT_TOO_MANY
import dev.proflyder.home.feature.chat.data.VoiceCapture
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import java.time.ZoneId
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.update

internal data class ChatUiState(
    val items: List<ChatItem> = emptyList(),
    val replyTo: ChatQuote? = null,
    val pending: List<LocalAttachment> = emptyList(),
    val draft: String = "",
    val recording: RecordingState = RecordingState.Idle,
    val loaded: Boolean = false,
    val failure: RemoteFailure? = null,
    val hasMore: Boolean = false,
    val session: ChatSession? = null,
    val activeTool: String? = null,
    val stoppableReplyId: String? = null,
    val editing: CardEdit? = null,
    val stash: ComposerStash? = null,
    val commands: List<ChatCommand>? = null,
    val palette: List<PaletteEntry> = emptyList(),
    val header: SessionHeaderView? = null,
) {
    val canSend: Boolean get() = draft.isNotBlank() || editing == null && pending.isNotEmpty()

    val attached: Int get() = pending.size + stash?.pending.orEmpty().size

    fun startEdit(edit: CardEdit, quote: ChatQuote, text: String): ChatUiState = copy(
        draft = text,
        replyTo = quote,
        pending = emptyList(),
        palette = emptyList(),
        editing = edit,
        stash = stash ?: ComposerStash(draft, replyTo, pending),
    )

    fun closeEdit(): ChatUiState = when (stash) {
        null -> this
        else -> copy(
            draft = stash.draft,
            replyTo = stash.replyTo,
            pending = stash.pending + pending,
            editing = null,
            stash = null,
        )
    }
}

internal data class ComposerStash(val draft: String, val replyTo: ChatQuote?, val pending: List<LocalAttachment>)

internal data class CardEdit(val messageId: String, val action: String)

internal sealed interface ChatIntent {
    data class InputChanged(val text: String) : ChatIntent
    data object Send : ChatIntent
    data object Refresh : ChatIntent
    data object LoadOlder : ChatIntent
    data class Reveal(val messageId: String) : ChatIntent
    data class ReplyTo(val bubble: ChatItem.Bubble) : ChatIntent
    data object CancelReply : ChatIntent
    data class Retry(val bubble: ChatItem.Bubble) : ChatIntent
    data class Discard(val bubble: ChatItem.Bubble) : ChatIntent
    data class AttachImage(val source: AttachmentSource) : ChatIntent
    data class AttachFile(val source: AttachmentSource) : ChatIntent
    data class RemovePending(val path: String) : ChatIntent
    data object StartRecording : ChatIntent
    data class FinishRecording(val send: Boolean) : ChatIntent
    data class ToggleVoice(val media: BubbleMedia) : ChatIntent
    data object Stop : ChatIntent
    data class Act(val action: SessionAction) : ChatIntent
    data class CardAction(val card: ChatItem.Card, val action: ChatCardAction) : ChatIntent
    data class PickCommand(val entry: PaletteEntry) : ChatIntent
    data class Suggest(val suggestion: ChatSuggestion) : ChatIntent
    data class HeaderAction(val action: ChatHeaderAction) : ChatIntent
}

internal sealed interface ChatEvent {
    data class Failure(val failure: RemoteFailure) : ChatEvent
    data class Rejected(val key: String) : ChatEvent
    data object Closed : ChatEvent
    data class Open(val sessionId: String) : ChatEvent
    data object ShowSessions : ChatEvent
    data object WatchBusy : ChatEvent
    data object FocusLost : ChatEvent
}

internal class ConversationSources(
    val key: ConversationKey,
    val repository: ChatRepository,
    val sessions: ChatSessionsRepository,
    val actions: SessionActions,
)

internal class ChatViewModel(
    private val sources: ConversationSources,
    private val media: ChatMedia,
    capture: VoiceCapture,
    private val player: VoicePlayer,
    private val zone: () -> ZoneId = ZoneId::systemDefault,
    private val now: () -> Long = System::currentTimeMillis,
) : StateViewModel<ChatUiState, ChatIntent, ChatEvent>(ChatUiState()) {
    private val recording = VoiceRecording(capture, viewModelScope)
    private val repository: ChatRepository = sources.repository
    private val acting = MutableStateFlow(emptySet<String>())
    private val requested = MutableStateFlow(false)
    private var loadingCommands = false
    private var revealing = false
    val sessionId: String get() = sources.key.sessionId
    val instance: String? get() = sources.key.instance

    init {
        viewModelScope.whileObserved(mutableState.subscriptionCount, ::timelineState)
        viewModelScope.whileObserved(mutableState.subscriptionCount) { sources.sessions.session(sources.key).map(::onSession) }
        recording.state.onEach(::onRecording).launchIn(viewModelScope)
    }

    override fun handle(intent: ChatIntent) {
        when (intent) {
            is ChatIntent.InputChanged -> onInput(intent.text)
            ChatIntent.Send -> send()
            ChatIntent.Refresh -> launch { report(repository.refresh()) }
            ChatIntent.LoadOlder -> if (currentState.hasMore) launch { repository.loadOlder() }
            is ChatIntent.ReplyTo -> replyTo(intent.bubble)
            ChatIntent.CancelReply -> updateState { if (editing != null) closeEdit() else copy(replyTo = null) }
            is ChatIntent.Retry -> retry(intent.bubble)
            is ChatIntent.Discard -> discard(intent.bubble)
            ChatIntent.Stop -> stop()
            is ChatIntent.Act -> act(intent.action)
            is ChatIntent.CardAction -> onCardAction(intent.card, intent.action)
            else -> handleInteractive(intent)
        }
    }

    suspend fun thumbnail(item: BubbleMedia, width: Int): Bitmap? = media.thumbnail(item.ref, width)

    suspend fun waveLevels(item: BubbleMedia): FloatArray? = media.waveLevels(item.ref, VoiceWaveView.BARS)

    private fun handleInteractive(intent: ChatIntent) {
        when (intent) {
            is ChatIntent.PickCommand -> pick(intent.entry)
            is ChatIntent.Reveal -> reveal(intent.messageId)
            is ChatIntent.Suggest -> repository.send(intent.suggestion.text, null)
            is ChatIntent.HeaderAction -> onHeaderAction(intent.action)
            else -> handleMedia(intent)
        }
    }

    private fun reveal(messageId: String) {
        if (revealing || !currentState.loaded) return
        revealing = true
        launch { if (!repository.loadBackTo(messageId)) emit(ChatEvent.FocusLost) }.invokeOnCompletion { revealing = false }
    }

    private fun onInput(text: String) {
        updateState { copy(draft = text, palette = paletteFor(text, commands)) }
        if (ChatPalette.opens(text) && currentState.commands == null) loadCommands()
    }

    private fun ChatUiState.paletteFor(text: String, commands: List<ChatCommand>?): List<PaletteEntry> =
        if (editing != null) emptyList() else ChatPalette.entries(text, commands.orEmpty(), now(), zone())

    private fun loadCommands() {
        if (loadingCommands) return
        loadingCommands = true
        launch { onCommands(repository.commands()) }.invokeOnCompletion { loadingCommands = false }
    }

    private fun onCommands(loaded: Outcome<List<ChatCommand>>) {
        val commands = (loaded as? Outcome.Success)?.value ?: return
        updateState { copy(commands = commands, palette = paletteFor(draft, commands)) }
    }

    private fun pick(entry: PaletteEntry) {
        when {
            entry.local != null -> runLocal(entry.local)
            entry.sendNow -> sendCommand(entry.text)
            else -> onInput(entry.text)
        }
    }

    private fun runLocal(command: LocalCommand) {
        updateState { copy(draft = "", palette = emptyList()) }
        when (command) {
            LocalCommand.NEW_CHAT -> launch { opened(sources.sessions.create(instance)) }
            LocalCommand.CHATS -> emit(ChatEvent.ShowSessions)
        }
    }

    private fun opened(outcome: Outcome<ChatSession>) {
        when (outcome) {
            is Outcome.Success -> emit(ChatEvent.Open(outcome.value.id))
            is Outcome.Failure -> report(outcome)
        }
    }

    private fun sendCommand(text: String) {
        repository.send(text, null)
        updateState { copy(draft = "", palette = emptyList(), replyTo = null) }
    }

    private fun onHeaderAction(action: ChatHeaderAction) {
        when {
            action.kind == ChatHeaderActionKind.RUN && action.watchId != null -> runWatch()
            else -> action.command?.let { repository.send(it, null) }
        }
    }

    private fun runWatch() {
        if (requested.value) return
        requested.value = true
        launch {
            ranWatch(repository.runWatch())
            requested.value = false
        }
    }

    private fun ranWatch(outcome: Outcome<ChatRunResult>) {
        when (outcome) {
            is Outcome.Success -> if (outcome.value == ChatRunResult.BUSY) emit(ChatEvent.WatchBusy)
            is Outcome.Failure -> report(outcome)
        }
    }

    private fun handleMedia(intent: ChatIntent) {
        when (intent) {
            is ChatIntent.AttachImage -> launch { accept(media.prepareImage(intent.source)) }
            is ChatIntent.AttachFile -> launch { accept(media.prepareFile(intent.source)) }
            is ChatIntent.RemovePending -> removePending(intent.path)
            ChatIntent.StartRecording -> if (recording.start()) player.release()
            is ChatIntent.FinishRecording -> finishRecording(intent.send)
            is ChatIntent.ToggleVoice -> launch { playVoice(intent.media) }
            else -> Unit
        }
    }

    private suspend fun playVoice(voice: BubbleMedia) {
        val played = media.localPath(voice.ref)?.let { player.toggle(viewModelScope, voice.key, it) }
        if (played != true) emit(ChatEvent.Rejected(REJECT_PLAYBACK))
    }

    private fun removePending(path: String) {
        val removed = currentState.pending.firstOrNull { it.path == path } ?: return
        updateState { copy(pending = pending - removed) }
        launch { media.discard(removed) }
    }

    private fun timelineState(): Flow<Unit> = combine(repository.timeline, player.playback, acting, requested, ::onTimeline)

    private fun onTimeline(timeline: ChatTimeline, voice: VoicePlayback?, busy: Set<String>, asked: Boolean) = updateState {
        copy(
            items = ChatItems.build(timeline, zone(), voice, busy),
            loaded = timeline.loaded,
            failure = timeline.failure,
            hasMore = timeline.hasMore,
            activeTool = timeline.activeTool,
            stoppableReplyId = timeline.streamingReplyId,
            header = timeline.header?.let { SessionHeaders.view(it, now(), zone(), asked) },
        )
    }

    private fun onSession(session: ChatSession) = updateState { copy(session = session) }

    private fun stop() {
        val id = currentState.stoppableReplyId ?: return
        launch { report(repository.stop(id)) }
    }

    private fun act(action: SessionAction) {
        launch { acted(action, sources.actions.perform(instance, action)) }
    }

    private fun acted(action: SessionAction, outcome: Outcome<Unit>) {
        report(outcome)
        if (outcome is Outcome.Success && action is SessionAction.Delete) emit(ChatEvent.Closed)
    }

    private fun onRecording(state: RecordingState) {
        updateState { copy(recording = state) }
        if (state is RecordingState.Active && state.elapsedMillis >= VoiceRecording.MAX_MILLIS) finishRecording(send = true)
    }

    private fun send() {
        val state = currentState
        if (!state.canSend) return
        state.editing?.let { return sendEdit(it, state.draft) }
        repository.send(state.draft, state.replyTo, state.pending)
        updateState { copy(draft = "", replyTo = null, pending = emptyList(), palette = emptyList()) }
    }

    private fun sendEdit(edit: CardEdit, text: String) {
        perform(edit.messageId, edit.action, text.trim()) { finishEdit(edit) }
    }

    private fun finishEdit(edit: CardEdit) = updateState { if (editing == edit) closeEdit() else this }

    private fun onCardAction(card: ChatItem.Card, action: ChatCardAction) {
        if (!card.enabled) return
        when (action.id) {
            EDIT_ACTION -> editCard(card, action)
            WORKER_COMMENT_ACTION, WORKER_ANSWER_ACTION -> commentCard(card, action)
            else -> perform(card.messageId, action.id, null)
        }
    }

    private fun editCard(card: ChatItem.Card, action: ChatCardAction) {
        val draft = card.card.reply?.draft ?: return
        val quote = ChatQuote(card.messageId, ChatRole.ASSISTANT, draft)
        updateState { startEdit(CardEdit(card.messageId, action.id), quote, draft) }
    }

    private fun commentCard(card: ChatItem.Card, action: ChatCardAction) {
        val quote = ChatQuote(card.messageId, ChatRole.ASSISTANT, card.card.title)
        updateState { startEdit(CardEdit(card.messageId, action.id), quote, "") }
    }

    private fun perform(messageId: String, action: String, text: String?, onDone: () -> Unit = {}) {
        if (messageId in acting.value) return
        acting.update { it + messageId }
        launch { finishAction(messageId, repository.act(messageId, action, text), onDone) }
    }

    private fun finishAction(messageId: String, outcome: Outcome<Unit>, onDone: () -> Unit) {
        acting.update { it - messageId }
        if (outcome is Outcome.Success) onDone()
        report(outcome)
    }

    private fun finishRecording(send: Boolean) {
        if (!send) return recording.cancel()
        launch { recording.stop()?.let(::sendVoice) }
    }

    private fun sendVoice(voice: LocalAttachment) {
        repository.send("", currentState.replyTo, listOf(voice))
        updateState { if (editing != null) closeEdit() else copy(replyTo = null) }
    }

    private fun accept(prepared: Prepared) {
        when (prepared) {
            is Prepared.Ready -> attach(prepared.attachment)
            is Prepared.Rejected -> emit(ChatEvent.Rejected(prepared.key))
        }
    }

    private fun attach(attachment: LocalAttachment) {
        if (currentState.attached >= MAX_PENDING) return refuse(attachment)
        updateState { copy(pending = pending + attachment) }
    }

    private fun refuse(attachment: LocalAttachment) {
        emit(ChatEvent.Rejected(REJECT_TOO_MANY))
        launch { media.discard(attachment) }
    }

    private fun replyTo(bubble: ChatItem.Bubble) {
        val id = bubble.messageId ?: return
        val quote = ChatQuote(id, if (bubble.mine) ChatRole.USER else ChatRole.ASSISTANT, bubble.text)
        updateState { closeEdit().copy(replyTo = quote) }
    }

    private fun retry(bubble: ChatItem.Bubble) {
        val clientId = bubble.clientId
        when {
            bubble.messageId == null && clientId != null -> repository.retryOutgoing(clientId)
            bubble.messageId != null && !bubble.mine -> launch { report(repository.retryReply(bubble.messageId)) }
            else -> Unit
        }
    }

    private fun discard(bubble: ChatItem.Bubble) {
        val clientId = bubble.clientId ?: return
        if (bubble.messageId == null) repository.discardOutgoing(clientId)
    }

    private fun report(outcome: Outcome<*>) {
        val failure = (outcome as? Outcome.Failure)?.failure ?: return
        if (currentState.loaded || currentState.items.isNotEmpty()) emit(ChatEvent.Failure(failure))
    }

    override fun onCleared() {
        recording.cancel()
        player.release()
    }

    private companion object {
        const val MAX_PENDING = 4
        const val EDIT_ACTION = "reply-edit"
        const val WORKER_COMMENT_ACTION = "track-worker-comment"
        const val WORKER_ANSWER_ACTION = "track-worker-answer"
    }
}

internal const val REJECT_PLAYBACK = "chat_voice_playback"

internal val BubbleMedia.ref: MediaRef get() = MediaRef(id, path)

@ContributesIntoMap(AppScope::class, binding = binding<SavedStateViewModelFactory>())
@ClassKey(ChatViewModel::class)
@Inject
class ChatViewModelSource internal constructor(
    private val components: ChatComponents,
) : SavedStateViewModelFactory {
    override fun create(savedState: SavedStateHandle): ViewModel {
        val destination = savedState.destination(ChatConversationDestination)
        val key = ConversationKey(
            instance = destination?.instance ?: components.selectedInstance,
            sessionId = destination?.sessionId ?: ChatRoute.LEGACY_SESSION_ID,
        )
        val sources = ConversationSources(key, components.repository(key), components.sessions, components.sessionActions)
        val media = components.media(key.instance)
        return ChatViewModel(sources, media, AudioVoiceRecorder(media::newVoiceFile), ChatVoicePlayer())
    }
}
