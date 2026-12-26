package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.Role
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.SavedStateViewModelFactory
import dev.proflyder.home.feature.nodes.NodeDestination
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.access.NodeBoard
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.AccessSessions
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.RelayRoutes
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppDoor
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.StockApps
import dev.proflyder.home.feature.nodes.hub.Approval
import dev.proflyder.home.feature.nodes.hub.isAccepted
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.problemOrNull
import dev.proflyder.home.feature.nodes.tap.AccessRequest
import dev.proflyder.home.feature.nodes.tap.AccessRequests
import dev.proflyder.home.feature.vpn.VpnRoutes
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNot
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

@Inject
internal class NodeServices(
    val board: NodeBoard,
    val sessions: AccessSessions,
    val apps: StockApps,
    val keys: NodeKeys,
    val routes: RelayRoutes,
    val clock: Clock,
    val requests: AccessRequests,
    val door: StockAppDoor,
)

internal class NodeViewModel(
    private val nodeId: String,
    private val services: NodeServices,
) : StateViewModel<NodeUiState, NodeIntent, NodeEvent>(NodeUiState()) {
    private val board = services.board
    private val signer = PromptSigner(services.keys, ::showPrompt) { emit(NodeEvent.DismissPrompt) }
    private var isLeaving = false
    private var comeback: Job? = null

    init {
        combine(board.nodes.filterNotNull(), services.sessions.state, services.routes.changes, ::show).launchIn(viewModelScope)
        combine(visibility.visible, services.requests.waiting, ::requestFor)
            .filterNotNull().onEach(::openRequested).launchIn(viewModelScope)
        visibility.visible.filterNot { it }.onEach { comeback?.cancel() }.launchIn(viewModelScope)
        viewModelScope.whileVisible(visibility, READ_PERIOD) { board.refresh(nodeId) }
        viewModelScope.whileVisible(visibility, CLOCK_PERIOD) { tick() }
    }

    override fun handle(intent: NodeIntent) {
        when (intent) {
            is NodeIntent.ShowTab -> showTab(intent.tab)
            is NodeIntent.ChooseApp -> chooseApp(intent.appId)
            is NodeIntent.ChooseTime -> updateState { copy(seconds = intent.seconds) }
            is NodeIntent.ChooseAssistantTime -> updateState { copy(assistantSeconds = intent.seconds) }
            is NodeIntent.ToggleClient -> toggleClient(intent.clientId)
            is NodeIntent.Signed -> signer.finish(intent.result)
            NodeIntent.Refresh -> refresh()
            NodeIntent.MoreHistory -> loadHistory(currentState.history.next)
            else -> handleAccess(intent)
        }
    }

    private fun handleAccess(intent: NodeIntent) {
        when (intent) {
            NodeIntent.OpenAccess -> orderOwn(GrantAction.GRANT_ACTION_OPEN)
            NodeIntent.RenewAccess -> orderOwn(GrantAction.GRANT_ACTION_RENEW)
            NodeIntent.CloseAccess -> closeAccess()
            NodeIntent.Stop -> stop()
            NodeIntent.Forget -> forget()
            is NodeIntent.OpenForClient -> openForClient(intent.clientId)
            is NodeIntent.CloseForClient -> closeForClient(intent)
            is NodeIntent.Revoke -> revoke(intent.clientId)
            else -> handleOutside(intent)
        }
    }

    private fun handleOutside(intent: NodeIntent) {
        when (intent) {
            NodeIntent.RestartConnector -> currentState.app?.let { board.restartConnector(nodeId, it.id) }
            NodeIntent.LaunchApp -> launchApp()
            NodeIntent.CopyAddress -> currentState.session?.let { emit(NodeEvent.Copy(it.address)) }
            NodeIntent.OpenVpn -> emit(NodeEvent.OpenRoute(Route.Link(VpnRoutes.MAIN)))
            NodeIntent.EnrolAgain -> emit(NodeEvent.OpenRoute(Route.Link(NodesRoutes.ENROL)))
            NodeIntent.AskStop -> emit(NodeEvent.ConfirmStop)
            NodeIntent.AskForget -> emit(NodeEvent.ConfirmForget)
            is NodeIntent.AskRevoke -> emit(NodeEvent.ConfirmRevoke(intent.client))
            else -> Unit
        }
    }

    private fun show(nodes: List<NodeSnapshot>, sessions: Map<SessionKey, AccessSession>, route: RelayRoute) {
        val node = nodes.firstOrNull { it.id == nodeId } ?: return leave()
        updateState { copy(node = node, route = route) }
        showApp(sessions)
        tick()
    }

    private fun showApp(sessions: Map<SessionKey, AccessSession>) {
        val appId = currentState.app?.id
        val session = appId?.let { sessions[SessionKey(nodeId, it)] }
        val phoneApp = appId?.let(services.apps::state) ?: StockAppState.UNKNOWN
        updateState { copy(session = session, phoneApp = phoneApp) }
    }

    private fun tick() = updateState { copy(nowNanos = services.clock.elapsedNanos(), nowMillis = services.clock.wallMillis()) }

    private fun leave() {
        if (isLeaving) return
        isLeaving = true
        emit(NodeEvent.OpenRoute(Route.Back))
    }

    private fun chooseApp(appId: String) {
        updateState { copy(chosenApp = appId) }
        showApp(services.sessions.state.value)
    }

    private fun showTab(tab: NodeTab) {
        updateState { copy(tab = tab, openedClient = null) }
        loadTab()
    }

    private fun loadTab() {
        when (currentState.tab) {
            NodeTab.ACCESS -> Unit
            NodeTab.CLIENTS -> loadClients()
            NodeTab.HISTORY -> loadNamedHistory()
        }
    }

    private fun refresh() {
        updateState { copy(isPulled = true) }
        loadTab()
        launch {
            board.refresh(nodeId)
            updateState { copy(isPulled = false) }
        }
    }

    private fun loadClients() {
        if (currentState.clients.isLoading) return
        updateState { copy(clients = clients.copy(isLoading = true)) }
        launch {
            val result = board.clients(nodeId) ?: return@launch
            val items = (result as? HubResult.Success)?.value ?: currentState.clients.items
            updateState { copy(clients = Listing(items, isLoaded = true, problem = result.problemOrNull())) }
        }
    }

    private fun loadNamedHistory() {
        if (!currentState.clients.isLoaded) loadClients()
        loadHistory(before = 0)
    }

    private fun loadHistory(before: Long) {
        if (currentState.history.isLoading) return
        updateState { copy(history = history.copy(isLoading = true)) }
        launch { board.history(nodeId, before)?.let { showHistory(it, isContinued = before > 0) } }
    }

    private fun showHistory(result: HubResult<HistorySlice>, isContinued: Boolean) {
        val page = (result as? HubResult.Success)?.value
        val earlier = currentState.history.items.takeIf { isContinued || page == null }.orEmpty()
        val items = (earlier + page?.lines.orEmpty()).distinctBy { it.sequence }
        val next = page?.nextBefore ?: currentState.history.next
        updateState { copy(history = Listing(items, isLoaded = true, problem = result.problemOrNull(), next = next)) }
    }

    private fun toggleClient(clientId: String) =
        updateState { copy(openedClient = clientId.takeIf { it != openedClient }) }

    private fun requestFor(isVisible: Boolean, request: AccessRequest?): AccessRequest? =
        request?.takeIf { isVisible && it.key.nodeId == nodeId }

    private fun openRequested(request: AccessRequest) {
        val key = services.requests.take(request) ?: return
        whileWorking(NodeWork.OPENING) {
            freshNode()?.takeIf { it.canOpenAccess(key.appId, services.clock.elapsedNanos()) }
                ?.let { openByDefault(it, key.appId) }
        }
    }

    private suspend fun freshNode(): NodeSnapshot? {
        board.nodes.filterNotNull().first()
        board.refresh(nodeId)
        return board.snapshot(nodeId)
    }

    private suspend fun openByDefault(node: NodeSnapshot, appId: String) {
        updateState { copy(node = node, tab = NodeTab.ACCESS, chosenApp = appId, seconds = GrantTimes.DEFAULT) }
        val result = ownOrder(GrantAction.GRANT_ACTION_OPEN)?.let { approve(it) }
        if (result?.isAccepted == true) awaitApp(SessionKey(nodeId, appId))
    }

    private fun awaitApp(key: SessionKey) {
        if (!visibility.visible.value) return
        comeback = viewModelScope.launch(start = CoroutineStart.UNDISPATCHED) { comeBack(key) }
    }

    private suspend fun comeBack(key: SessionKey) {
        val app = withTimeoutOrNull(COMEBACK_LIMIT) { services.door.openings(key).filterNotNull().first() }
        app?.let { emit(NodeEvent.Launch(it)) }
    }

    private fun orderOwn(action: GrantAction) {
        ownOrder(action)?.let { order(NodeWork.OPENING, it) }
    }

    private fun ownOrder(action: GrantAction): GrantOrder? {
        val app = currentState.app ?: return null
        val seconds = currentState.chosenTime ?: return null
        val record = currentState.node?.record ?: return null
        return GrantOrder(action, record.clientId, record.storedRole, app.id, seconds)
    }

    private fun openForClient(clientId: String) {
        val app = currentState.assistantApp ?: return
        val seconds = currentState.chosenAssistantTime ?: return
        order(NodeWork.FOR_CLIENT, GrantOrder(GrantAction.GRANT_ACTION_OPEN, clientId, Role.ROLE_ASSISTANT, app.id, seconds))
    }

    private fun closeForClient(intent: NodeIntent.CloseForClient) {
        val role = roleOf(intent.clientId) ?: return
        order(NodeWork.CLOSING_CLIENT, GrantOrder(GrantAction.GRANT_ACTION_CLOSE, intent.clientId, role, intent.appId))
    }

    private fun revoke(clientId: String) {
        val role = roleOf(clientId) ?: return
        order(NodeWork.REVOKING, GrantOrder(GrantAction.GRANT_ACTION_REVOKE_CLIENT, clientId, role))
    }

    private fun roleOf(clientId: String): Role? {
        val own = currentState.node?.record?.takeIf { it.clientId == clientId }?.storedRole
        return own ?: currentState.clients.items.firstOrNull { it.id == clientId }?.role
    }

    private fun order(work: NodeWork, order: GrantOrder) = whileWorking(work) { approve(order) }

    private suspend fun approve(order: GrantOrder): HubResult<Approval>? {
        val result = board.approve(nodeId, order, signer) ?: return null
        report(result)
        if (currentState.tab == NodeTab.CLIENTS) loadClients()
        return result
    }

    private fun report(result: HubResult<Approval>) {
        val problem = result.problemOrNull()
        val approval = (result as? HubResult.Success)?.value
        if (problem != null) emit(NodeEvent.Failure(problem))
        if (approval is Approval.OtherRole) emit(NodeEvent.Message(R.string.nodes_other_role))
        if (approval is Approval.KeyFailed) emit(NodeEvent.Message(keyFailureText(approval.reason)))
    }

    private fun closeAccess() {
        val app = currentState.app ?: return
        whileWorking(NodeWork.CLOSING) {
            if (!board.closeOwnAccess(nodeId, app.id)) emit(NodeEvent.Message(R.string.nodes_close_pending))
        }
    }

    private fun stop() = whileWorking(NodeWork.STOPPING) {
        board.lock(nodeId)?.problemOrNull()?.let { emit(NodeEvent.Failure(it)) }
    }

    private fun forget() = whileWorking(NodeWork.REVOKING) {
        if (!board.forget(nodeId)) emit(NodeEvent.Message(R.string.nodes_not_saved))
    }

    private fun whileWorking(work: NodeWork, block: suspend () -> Unit) {
        if (!currentState.isFree) return
        comeback?.cancel()
        updateState { copy(work = work) }
        launch {
            block()
            updateState { copy(work = NodeWork.NONE) }
        }
    }

    private fun launchApp() {
        val app = currentState.app?.takeIf { currentState.canOpenApp } ?: return
        services.apps.launchIntent(app.id)?.let { emit(NodeEvent.Launch(it)) }
    }

    private fun showPrompt(prompt: SignaturePrompt) = emit(NodeEvent.Sign(prompt))

    override fun onCleared() = signer.finish(DeviceSignatureResult.Cancelled)

    private companion object {
        val COMEBACK_LIMIT = 10.seconds
    }
}

internal fun keyFailureText(reason: DeviceSignatureFailure): Int = when (reason) {
    DeviceSignatureFailure.KEY_INVALIDATED, DeviceSignatureFailure.KEY_MISSING -> R.string.nodes_key_invalidated
    DeviceSignatureFailure.AUTHENTICATION -> R.string.nodes_biometric_failed
    DeviceSignatureFailure.UNSUPPORTED -> R.string.nodes_support_biometric
    DeviceSignatureFailure.KEYSTORE -> R.string.nodes_problem_internal
}

@ContributesIntoMap(AppScope::class, binding = binding<SavedStateViewModelFactory>())
@ClassKey(NodeViewModel::class)
@Inject
class NodeViewModelSource internal constructor(
    private val services: NodeServices,
) : SavedStateViewModelFactory {
    override fun create(savedState: SavedStateHandle): ViewModel =
        NodeViewModel(savedState.destination(NodeDestination)?.nodeId.orEmpty(), services)
}
