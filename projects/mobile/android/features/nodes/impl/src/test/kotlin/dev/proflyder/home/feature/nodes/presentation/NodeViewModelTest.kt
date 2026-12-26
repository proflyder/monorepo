package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.Role
import agenthub.proto.channel.v1.AuditAction
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.devicekey.SigningKey
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.ASSISTANT_APP_ID
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.hub.Approval
import dev.proflyder.home.feature.nodes.hub.ApprovalAsk
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistoryLine
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.stopAndWait
import dev.proflyder.home.feature.vpn.VpnRoutes
import java.security.Signature
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NodeViewModelTest {
    private val record = NodesHarness.localRecord()
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record)
    private val gateway = harness.gateway
    private val assistant = NodeClient(NodeFixtures.ASSISTANT_ID, "assistant", Role.ROLE_ASSISTANT, 0)
    private val viewModel by lazy { NodeViewModel(record.id, harness.services) }

    @Before
    fun setUp() = Dispatchers.setMain(Dispatchers.Unconfined)

    @After
    fun tearDown() {
        stopAndWait(viewModel.viewModelScope)
        harness.close()
        Dispatchers.resetMain()
    }

    @Test
    fun openingOrdersTheChosenTimeAndEnablesTheApp() = runBlocking {
        read()
        gateway.approving = { _, _, _ -> HubResult.Success(Approval.Accepted(NodeFixtures.grant())).also { grantOpens() } }
        viewModel.dispatch(NodeIntent.ChooseTime(4 * HOUR))
        viewModel.dispatch(NodeIntent.OpenAccess)

        val state = state { it.canOpenApp && it.isFree }
        assertEquals(GrantOrder(GrantAction.GRANT_ACTION_OPEN, record.clientId, Role.ROLE_OWNER, T3_APP_ID, 4 * HOUR), gateway.orders.single())
        assertEquals("http://127.0.0.1:${record.ports[T3_APP_ID]}", state.session?.address)

        viewModel.dispatch(NodeIntent.LaunchApp)
        assertEquals("launch.$T3_APP_ID", (event() as NodeEvent.Launch).intent.action)
        viewModel.dispatch(NodeIntent.CopyAddress)
        assertEquals(NodeEvent.Copy(checkNotNull(state.session).address), event())
        viewModel.dispatch(NodeIntent.RenewAccess)
        state { gateway.orders.size == 2 }
        assertEquals(GrantAction.GRANT_ACTION_RENEW, gateway.orders.last().action)
    }

    @Test
    fun aTappedQuestionOrdersTheDefaultTimeOnceThePageIsVisible() = runBlocking {
        viewModel.dispatch(NodeIntent.ChooseTime(4 * HOUR))
        harness.requests.put(SessionKey(record.id, T3_APP_ID))
        assertTrue(gateway.orders.isEmpty())

        viewModel.visibility.started()

        state { gateway.orders.isNotEmpty() && it.isFree }
        assertEquals(GrantOrder(GrantAction.GRANT_ACTION_OPEN, record.clientId, Role.ROLE_OWNER, T3_APP_ID, HOUR), gateway.orders.single())
        assertEquals(null, harness.requests.waiting.value)
    }

    @Test
    fun aTappedQuestionBringsTheOwnerBackOnceTheVpnIsUp() = runBlocking {
        harness.routes.changes.value = RelayRoute.VPN_STARTING
        openFromTheQuestion()
        assertNoEvent()

        harness.routes.changes.value = RelayRoute.OPEN
        val launch = event() as NodeEvent.Launch
        assertEquals("launch.$T3_APP_ID", launch.intent.action)
        assertEquals(Lifecycle.State.STARTED, launch.minState)

        harness.routes.changes.value = RelayRoute.VPN_STARTING
        harness.routes.changes.value = RelayRoute.OPEN
        assertNoEvent()
    }

    @Test
    fun aPageLeftInBetweenStartsNothing() = runBlocking {
        harness.routes.changes.value = RelayRoute.VPN_STARTING
        openFromTheQuestion()
        viewModel.visibility.stopped()
        viewModel.visibility.started()
        harness.routes.changes.value = RelayRoute.OPEN

        assertNoEvent()
    }

    @Test
    fun theOwnerIsBroughtBackForTenSecondsAtMost() = runBlocking {
        val main = UnconfinedTestDispatcher()
        Dispatchers.setMain(main)
        harness.routes.changes.value = RelayRoute.VPN_STARTING
        openFromTheQuestion()
        main.scheduler.advanceTimeBy(10.seconds)
        main.scheduler.runCurrent()
        harness.routes.changes.value = RelayRoute.OPEN

        assertNoEvent()
    }

    @Test
    fun aRefusedFingerprintStartsNothing() = runBlocking {
        grantOpensAfterApproval(Approval.Cancelled)
        harness.requests.put(key)
        viewModel.visibility.started()
        state { gateway.orders.isNotEmpty() && it.isFree }
        harness.session(key) { it?.isListening == true }

        assertNoEvent()
    }

    @Test
    fun aGrantOpenedByHandAndAClosingInBetweenStartNothing() = runBlocking {
        read()
        viewModel.visibility.started()
        grantOpensAfterApproval()
        viewModel.dispatch(NodeIntent.OpenAccess)
        state { it.canOpenApp && it.isFree }
        assertNoEvent()

        harness.routes.changes.value = RelayRoute.VPN_STARTING
        gateway.reading = HubResult.Success(NodeFixtures.reading())
        viewModel.dispatch(NodeIntent.CloseAccess)
        state { it.session == null && it.isFree }
        openFromTheQuestion()
        gateway.reading = HubResult.Success(NodeFixtures.reading())
        viewModel.dispatch(NodeIntent.CloseAccess)
        state { it.session == null && it.isFree }
        harness.routes.changes.value = RelayRoute.OPEN
        viewModel.dispatch(NodeIntent.OpenAccess)
        state { it.canOpenApp && it.isFree }
        assertNoEvent()
    }

    private suspend fun openFromTheQuestion() {
        grantOpensAfterApproval()
        harness.requests.put(key)
        if (!viewModel.visibility.visible.value) viewModel.visibility.started()
        state { it.session?.isListening == true && it.isFree }
    }

    private fun grantOpensAfterApproval(answer: Approval = Approval.Accepted(NodeFixtures.grant())) {
        gateway.approving = { _, _, _ -> HubResult.Success(answer).also { grantOpens() } }
    }

    private suspend fun assertNoEvent() = assertNull(withTimeoutOrNull(200) { viewModel.events.first() })

    @Test
    fun aTappedQuestionOrdersNothingWhenAccessIsOpenLockedOrUnreachable() = runBlocking {
        viewModel.visibility.started()
        listOf(
            HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant()))),
            HubResult.Success(NodeFixtures.reading(isLocked = true)),
            HubResult.Failed(HubFailure.UNREACHABLE),
        ).forEach { assertAsksNothing(it) }
    }

    private suspend fun assertAsksNothing(reading: HubResult<NodeReading>) {
        state { it.isFree }
        gateway.reading = reading
        val before = gateway.calls.size
        harness.requests.put(SessionKey(record.id, T3_APP_ID))
        state { harness.requests.waiting.value == null && gateway.calls.size > before && it.isFree }
        assertTrue(gateway.orders.isEmpty())
    }

    @Test
    fun anOldRequestAndOneForAnotherMachineOrderNothing() = runBlocking {
        read()
        harness.requests.put(SessionKey(NodeFixtures.nodeId(2), T3_APP_ID))
        viewModel.visibility.started()
        assertEquals(NodeFixtures.nodeId(2), harness.requests.waiting.value?.key?.nodeId)
        viewModel.visibility.stopped()
        harness.requests.put(SessionKey(record.id, T3_APP_ID))
        harness.clock.advanceMillis(1.minutes.inWholeMilliseconds)
        viewModel.visibility.started()

        assertEquals(null, harness.requests.waiting.value)
        assertTrue(viewModel.state.value.isFree)
        assertTrue(gateway.orders.isEmpty())
    }

    @Test
    fun theAppIsNotLaunchedAwayFromHomeWithoutTheVpn() = runBlocking {
        grantOpens()
        read()
        state { it.canOpenApp }
        harness.routes.changes.value = RelayRoute.VPN_OFF
        assertFalse(state { it.route == RelayRoute.VPN_OFF }.canOpenApp)
        viewModel.dispatch(NodeIntent.LaunchApp)
        viewModel.dispatch(NodeIntent.OpenVpn)

        assertEquals(NodeEvent.OpenRoute(Route.Link(VpnRoutes.MAIN)), event())
    }

    @Test
    fun aRefusalIsReportedAndTheFormStaysUsable() = runBlocking {
        read()
        gateway.approving = { _, _, _ -> HubResult.Denied(DenyCode.DENY_CODE_DURATION_NOT_ALLOWED, 0) }
        viewModel.dispatch(NodeIntent.OpenAccess)

        assertEquals(NodeEvent.Failure(NodeProblem.Refused(DenyCode.DENY_CODE_DURATION_NOT_ALLOWED)), event())
        assertTrue(state { it.isFree }.isFree)
    }

    @Test
    fun anotherRoleInTheStatementIsReported() = runBlocking {
        read()
        gateway.approving = { _, _, _ -> HubResult.Success(Approval.OtherRole) }
        viewModel.dispatch(NodeIntent.OpenAccess)

        assertEquals(NodeEvent.Message(R.string.nodes_other_role), event())
    }

    @Test
    fun aLostKeyIsReportedWithoutAPrompt() = runBlocking {
        read()
        gateway.approving = { record, _, signer -> HubResult.Success(approvalOf(signer.sign(ask(record.id)))) }
        harness.keys.signing = SigningKey.Failed(DeviceSignatureFailure.KEY_INVALIDATED)
        viewModel.dispatch(NodeIntent.OpenAccess)

        assertEquals(NodeEvent.Message(R.string.nodes_key_invalidated), event())
    }

    @Test
    fun thePromptGetsTheStatementAndOneAnswer() = runBlocking {
        read()
        val signed = CompletableDeferred<DeviceSignatureResult>()
        gateway.approving = { record, _, signer ->
            signed.complete(signer.sign(ask(record.id)))
            HubResult.Success(Approval.Cancelled)
        }
        harness.keys.signing = SigningKey.Ready(Signature.getInstance("SHA256withECDSA"))
        viewModel.dispatch(NodeIntent.OpenAccess)

        assertEquals("studio", (event() as NodeEvent.Sign).prompt.nodeName)
        viewModel.dispatch(NodeIntent.OpenAccess)
        viewModel.dispatch(NodeIntent.Signed(DeviceSignatureResult.Cancelled))
        assertEquals(DeviceSignatureResult.Cancelled, withTimeout(NodesHarness.LIMIT) { signed.await() })
        state { it.isFree }
        assertEquals(1, gateway.orders.size)
    }

    @Test
    fun anUnconfirmedClosingIsSaid() = runBlocking {
        grantOpens()
        read()
        gateway.closing = HubResult.Failed(HubFailure.UNREACHABLE)
        viewModel.dispatch(NodeIntent.CloseAccess)

        assertEquals(NodeEvent.Message(R.string.nodes_close_pending), event())
        assertTrue(harness.sessions.state.value.isEmpty())
    }

    @Test
    fun stoppingAndForgettingAskFirst() = runBlocking {
        read()
        viewModel.dispatch(NodeIntent.AskStop)
        assertEquals(NodeEvent.ConfirmStop, event())
        viewModel.dispatch(NodeIntent.AskForget)
        assertEquals(NodeEvent.ConfirmForget, event())
        assertFalse(gateway.calls.any { it.startsWith("lock") })

        viewModel.dispatch(NodeIntent.Stop)
        state { it.isFree && "lock studio" in gateway.calls }
        viewModel.dispatch(NodeIntent.Forget)
        assertEquals(NodeEvent.OpenRoute(Route.Back), event())
    }

    @Test
    fun theAssistantGetsItsOwnTimeAndAClientCanBeClosedAndRemoved() = runBlocking {
        read()
        gateway.clients = HubResult.Success(listOf(assistant))
        viewModel.dispatch(NodeIntent.ShowTab(NodeTab.CLIENTS))
        state { it.clients.items == listOf(assistant) }
        viewModel.dispatch(NodeIntent.ToggleClient(assistant.id))
        viewModel.dispatch(NodeIntent.ChooseAssistantTime(30 * 24 * HOUR))
        viewModel.dispatch(NodeIntent.OpenForClient(assistant.id))
        state { it.isFree && gateway.orders.size == 1 }
        viewModel.dispatch(NodeIntent.CloseForClient(assistant.id, ASSISTANT_APP_ID))
        state { it.isFree && gateway.orders.size == 2 }
        viewModel.dispatch(NodeIntent.AskRevoke(assistant))
        assertEquals(NodeEvent.ConfirmRevoke(assistant), event())
        viewModel.dispatch(NodeIntent.Revoke(assistant.id))
        state { it.isFree && gateway.orders.size == 3 }

        val expected = listOf(
            GrantOrder(GrantAction.GRANT_ACTION_OPEN, assistant.id, Role.ROLE_ASSISTANT, ASSISTANT_APP_ID, 30 * 24 * HOUR),
            GrantOrder(GrantAction.GRANT_ACTION_CLOSE, assistant.id, Role.ROLE_ASSISTANT, ASSISTANT_APP_ID),
            GrantOrder(GrantAction.GRANT_ACTION_REVOKE_CLIENT, assistant.id, Role.ROLE_ASSISTANT),
        )
        assertEquals(expected, gateway.orders)
        assertEquals(setOf(record.id), harness.store.records.value.orEmpty().map { it.id }.toSet())
    }

    @Test
    fun historyIsPagedAndKeepsItsLinesWhenAPageFails() = runBlocking {
        read()
        gateway.pages = { before -> HubResult.Success(if (before == 0L) page(9, 8, next = 8) else page(8, 7, next = 0)) }
        viewModel.dispatch(NodeIntent.ShowTab(NodeTab.HISTORY))
        assertEquals(8L, state { it.history.isLoaded && it.clients.isLoaded }.history.next)
        viewModel.dispatch(NodeIntent.MoreHistory)
        val all = state { it.history.next == 0L && it.history.items.size == 3 }.history
        assertEquals(listOf(9L, 8L, 7L), all.items.map { it.sequence })

        gateway.pages = { HubResult.Denied(DenyCode.DENY_CODE_RATE_LIMITED, 1) }
        viewModel.dispatch(NodeIntent.Refresh)
        assertEquals(3, state { it.history.problem != null }.history.items.size)
    }

    @Test
    fun aKeyReplacementLeadsToEnrolmentAndTheLostMachineClosesThePage() = runBlocking {
        read()
        viewModel.dispatch(NodeIntent.EnrolAgain)
        assertEquals(NodeEvent.OpenRoute(Route.Link(NodesRoutes.ENROL)), event())
        harness.store.remove(record.id)
        assertEquals(NodeEvent.OpenRoute(Route.Back), event())
    }

    @Test
    fun timesFollowTheLimitOfTheMachine() {
        assertEquals(emptyList<Int>(), GrantTimes.upTo(0))
        assertEquals(listOf(10 * 60), GrantTimes.upTo(10.minutes.inWholeSeconds.toInt()))
        assertEquals(listOf(HOUR / 4, HOUR, 2 * HOUR), GrantTimes.upTo(2 * HOUR))
        assertEquals(listOf(HOUR / 4, HOUR, 4 * HOUR, 8 * HOUR), GrantTimes.upTo(30 * 24 * HOUR))
        val state = NodeUiState(node = NodeFixtures.snapshot(), seconds = 100 * HOUR)
        assertEquals(8 * HOUR, state.chosenTime)
        assertEquals(StockAppState.UNKNOWN, state.phoneApp)
    }

    @Test
    fun theAssistantTimeFollowsTheLimitAndNeedsAnApp() = runBlocking {
        gateway.reading = HubResult.Success(NodeFixtures.reading().copy(assistantApps = listOf(NodeFixtures.assistantApp(2 * HOUR))))
        read()
        viewModel.dispatch(NodeIntent.OpenForClient(assistant.id))
        state { it.isFree && gateway.orders.size == 1 }
        assertEquals(GrantOrder(GrantAction.GRANT_ACTION_OPEN, assistant.id, Role.ROLE_ASSISTANT, ASSISTANT_APP_ID, 2 * HOUR), gateway.orders.single())

        gateway.reading = HubResult.Success(NodeFixtures.reading().copy(assistantApps = emptyList()))
        viewModel.dispatch(NodeIntent.Refresh)
        state { it.assistantApp == null && !it.isPulled }
        viewModel.dispatch(NodeIntent.OpenForClient(assistant.id))
        assertEquals(1, gateway.orders.size)
    }

    private suspend fun read() {
        viewModel.dispatch(NodeIntent.Refresh)
        state { it.app != null && !it.isPulled }
    }

    private fun grantOpens() {
        gateway.reading = HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant())))
    }

    private fun ask(nodeId: String) = ApprovalAsk(record, GrantStatement.newBuilder().setNodeId(nodeId).build(), byteArrayOf(1), 2.minutes)

    private fun approvalOf(result: DeviceSignatureResult): Approval =
        if (result is DeviceSignatureResult.Failed) Approval.KeyFailed(result.reason) else Approval.Cancelled

    private fun page(vararg sequences: Long, next: Long) = HistorySlice(sequences.map(::line), next)

    private fun line(sequence: Long) =
        HistoryLine(sequence, 0, "phone", T3_APP_ID, AuditAction.AUDIT_ACTION_OPEN_GRANT, true, DenyCode.DENY_CODE_UNSPECIFIED, HOUR)

    private suspend fun event(): NodeEvent = withTimeout(NodesHarness.LIMIT) { viewModel.events.first() }

    private suspend fun state(isReached: (NodeUiState) -> Boolean): NodeUiState =
        withTimeout(NodesHarness.LIMIT) { viewModel.state.first(isReached) }
}
