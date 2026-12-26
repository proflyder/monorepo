package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.Enrolled
import agenthub.proto.channel.v1.EnrolmentPrepared
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.Role
import androidx.lifecycle.viewModelScope
import com.google.protobuf.ByteString
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.FakeHub
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.FakeNodeStore
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.enrol.EnrolStage
import dev.proflyder.home.feature.nodes.enrol.Enroller
import dev.proflyder.home.feature.nodes.enrol.EnrolmentRun
import dev.proflyder.home.feature.nodes.enrol.InviteInbox
import dev.proflyder.home.feature.nodes.guard
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.stopAndWait
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class EnrolViewModelTest {
    private val inbox = InviteInbox()
    private val keys = FakeNodeKeys()
    private val answer = CompletableDeferred<HubResult<GuardFrame>>()
    private val hub = FakeHub { if (it.hasPrepareEnrolment()) prepared() else answer.await() }
    private var store = FakeNodeStore()
    private val invite = ContractFixtures.enrolment("invite")
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val enroller by lazy { Enroller(hub, keys, store, FakeAppLogger(), Dispatchers.IO) }
    private val run by lazy { EnrolmentRun(enroller, scope) }
    private val viewModel by lazy { EnrolViewModel(enroller, run, inbox) }

    @Before
    fun setUp() = Dispatchers.setMain(Dispatchers.Unconfined)

    @After
    fun tearDown() {
        stopAndWait(viewModel.viewModelScope)
        stopAndWait(scope)
        Dispatchers.resetMain()
    }

    @Test
    fun aScannedInviteFillsTheFormButStartsNothing() {
        inbox.put(invite)

        assertEquals(invite, viewModel.state.value.invite)
        assertTrue(viewModel.state.value.canStart)
        assertNull(inbox.invite.value)
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun aBadInviteIsAnErrorUntilItIsEdited() {
        viewModel.dispatch(EnrolIntent.Edit("agenthub1:broken"))
        viewModel.dispatch(EnrolIntent.Start)
        assertEquals(EnrolError.InvalidInvite, viewModel.state.value.error)

        viewModel.dispatch(EnrolIntent.Edit(invite))
        assertNull(viewModel.state.value.error)
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun aPhoneWithoutSupportCannotStart() {
        keys.phone = PhoneSupport.NO_BIOMETRIC
        viewModel.dispatch(EnrolIntent.Edit(invite))
        viewModel.dispatch(EnrolIntent.Start)

        assertFalse(viewModel.state.value.isWorking)
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun theCodeIsShownWhileTheMachineWaitsAndThenThePageOpens() = runBlocking {
        start()
        assertEquals(8, state { it.code != null }.code?.length)

        answer.complete(guard { setEnrolled(enrolled()) })

        val events = withTimeout(NodesHarness.LIMIT) { viewModel.events.take(2).toList() }
        val page = Route.Link(NodesRoutes.node(ContractFixtures.nodeId))
        assertEquals(listOf(EnrolEvent.OpenRoute(Route.Back), EnrolEvent.OpenRoute(page)), events)
        assertEquals("", viewModel.state.value.invite)
    }

    @Test
    fun aRefusalIsShownAndTheCodeDisappears() = runBlocking {
        start()
        answer.complete(HubResult.Denied(DenyCode.DENY_CODE_ENROLMENT_REFUSED, 0))

        val refused = EnrolOutcome.Refused(NodeProblem.Refused(DenyCode.DENY_CODE_ENROLMENT_REFUSED))
        val state = state { it.error != null }
        assertEquals(EnrolError.Ended(refused), state.error)
        assertNull(state.code)
    }

    @Test
    fun aLostConnectionAsksForANewInvite() = runBlocking {
        start()
        state { it.code != null }
        answer.complete(HubResult.Failed(HubFailure.CLOSED))

        val state = state { it.error != null }
        assertEquals(EnrolError.Ended(EnrolOutcome.ConnectionLost), state.error)
        assertEquals("", state.invite)
        assertFalse(state.isWorking)
    }

    @Test
    fun theEnrolmentSurvivesItsPage() = runBlocking {
        start()
        val code = state { it.code != null }.code
        stopAndWait(viewModel.viewModelScope)

        val next = EnrolViewModel(enroller, run, inbox)
        assertEquals(code, next.state.value.code)
        stopAndWait(next.viewModelScope)
        answer.complete(guard { setEnrolled(enrolled()) })

        withTimeout(NodesHarness.LIMIT) { run.stage.first { it is EnrolStage.Ended } }
        assertEquals(1, store.records.value.orEmpty().size)
        val later = EnrolViewModel(enroller, run, inbox)
        assertEquals(EnrolStage.Idle, run.stage.value)
        assertFalse(later.state.value.isWorking)
        stopAndWait(later.viewModelScope)
    }

    @Test
    fun cancellingKeepsTheInviteAndIgnoresALaterAnswer() = runBlocking {
        start()
        state { it.code != null }
        viewModel.dispatch(EnrolIntent.Cancel)
        answer.complete(guard { setEnrolled(enrolled()) })

        assertFalse(viewModel.state.value.isWorking)
        assertEquals(invite, viewModel.state.value.invite)
        assertTrue(store.records.value.orEmpty().isEmpty())
    }

    @Test
    fun aKnownMachineIsNamedBeforeItsKeyIsReplaced() = runBlocking {
        store = FakeNodeStore(NodeFixtures.record().copy(id = ContractFixtures.nodeId, keySha256 = ContractFixtures.key("node", "sha256")))
        start()

        assertEquals("studio", state { it.code != null }.knownName)
    }

    private fun start() {
        viewModel.dispatch(EnrolIntent.Edit(invite))
        viewModel.dispatch(EnrolIntent.Start)
    }

    private fun prepared(): HubResult<GuardFrame> =
        guard { setEnrolmentPrepared(EnrolmentPrepared.newBuilder().setNonce(ByteString.copyFrom(ByteArray(32)))) }

    private fun enrolled(): Enrolled.Builder =
        Enrolled.newBuilder().setClientId(NodeFixtures.clientId).setRole(Role.ROLE_OWNER).setNodeName("studio").addAppIds("t3-owner")

    private suspend fun state(isReached: (EnrolUiState) -> Boolean): EnrolUiState =
        withTimeout(NodesHarness.LIMIT) { viewModel.state.first(isReached) }
}
