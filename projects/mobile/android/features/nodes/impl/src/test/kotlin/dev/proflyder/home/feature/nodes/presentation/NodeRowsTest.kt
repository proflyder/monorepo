package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.access.NodeLive
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.vpn.VpnHoldState
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class NodeRowsTest {
    private val context = RuntimeEnvironment.getApplication()
    private val texts = NodeTexts(context)
    private val rows = NodeScreenRows(texts)
    private val machines = MachineRows(texts)
    private val enrol = EnrolTexts(texts)

    @Test
    fun aClosedMachineOffersOnlyOpening() {
        assertTrue(keys(ScreenStates.closed).containsAll(listOf("status", "times", "open", "assistant", "forget", "stop")))
        assertFalse(keys(ScreenStates.closed).any { it in setOf("launch", "close", "renew", "address") })
    }

    @Test
    fun anOpenMachineShowsTheAddressTheDeadlineAndTheWaysOut() {
        val shown = keys(ScreenStates.open)

        assertTrue(shown.containsAll(listOf("deadline", "address", "launch", "renew", "close")))
        assertFalse("open" in shown)
        assertTrue(button(ScreenStates.open, "launch").isEnabled)
        assertEquals("1 h 30 min", entry(ScreenStates.open, "deadline").value)
    }

    @Test
    fun everyVpnStateSaysWhyTheAppCannotOpen() {
        val actions = mapOf(
            VpnHoldState.STARTING to null,
            VpnHoldState.SWITCHED_OFF to NodeIntent.RestartConnector,
            VpnHoldState.UNAVAILABLE to NodeIntent.RestartConnector,
            VpnHoldState.PERMISSION_NEEDED to NodeIntent.OpenVpn,
            VpnHoldState.OTHER_VPN to NodeIntent.OpenVpn,
        )
        actions.forEach { (hold, action) -> assertHeldUp(hold, action) }
    }

    private fun assertHeldUp(hold: VpnHoldState, action: NodeIntent?) {
        val state = ScreenStates.open.copy(hold = hold)
        val offered = rows.of(state).filterIsInstance<NodeRow.Button<NodeIntent>>().map { it.intent }
        assertTrue(hold.name, "vpn" in keys(state))
        assertFalse(hold.name, button(state, "launch").isEnabled)
        assertTrue(hold.name, action == null || action in offered)
    }

    @Test
    fun aTakenAddressOffersTheSameAddressAgain() {
        assertTrue(keys(ScreenStates.addressTaken).containsAll(listOf("taken", "retry")))
        assertFalse(button(ScreenStates.addressTaken, "launch").isEnabled)
        val starting = ScreenStates.open.copy(session = ScreenStates.session.copy(link = SessionLink.STARTING))
        assertFalse(button(starting, "launch").isEnabled)
    }

    @Test
    fun aStrangerAndABrokenStreamAreShown() =
        assertTrue(keys(ScreenStates.stranger).containsAll(listOf("stream", "stranger")))

    @Test
    fun aPhoneWithoutATrustedClientGetsNoAddress() {
        listOf(StockAppState.UNKNOWN, StockAppState.MISSING, StockAppState.UNTRUSTED).forEach(::assertNoAddress)
    }

    private fun assertNoAddress(state: StockAppState) {
        val shown = keys(ScreenStates.open.copy(phoneApp = state))
        assertTrue(state.name, "phone-app" in shown)
        assertFalse(state.name, "launch" in shown || "address" in shown)
        assertTrue(state.name, "close" in shown)
    }

    @Test
    fun aLockedARemovedAndAKeylessMachineExplainThemselves() {
        assertTrue("locked" in keys(ScreenStates.locked))
        assertFalse("open" in keys(ScreenStates.locked))
        assertEquals(listOf("status", "forget"), keys(ScreenStates.removed))
        assertTrue(keys(ScreenStates.lostKey).containsAll(listOf("key-note", "key-button")))
    }

    @Test
    fun severalAppsAreChosenWithPills() {
        val choice = rows.of(ScreenStates.twoApps).filterIsInstance<NodeRow.Choice<NodeIntent>>().first { it.key == "app-choice" }
        assertEquals(listOf("T3 Code", "terminal"), choice.options.map { it.label })
        assertEquals("Not running", entry(ScreenStates.twoApps.copy(chosenApp = "terminal"), "app").value)
        assertFalse("app-choice" in keys(ScreenStates.closed))
    }

    @Test
    fun aViewerSeesNoAssistantRow() {
        val viewer = NodeFixtures.record().copy(role = Role.ROLE_VIEWER.name)
        val state = ScreenStates.closed.copy(node = NodeFixtures.snapshot(record = viewer))
        assertFalse("assistant" in keys(state))
    }

    @Test
    fun theStageOfEveryMachineIsVisibleInTheList() {
        val stages = machines.of(ScreenStates.machines).filterIsInstance<NodeRow.Entry<MachinesIntent>>().map { it.subtitle }
        assertEquals("Open, 1 h 30 min left", stages[0])
        assertEquals("Online, closed", stages[1])
        assertTrue(checkNotNull(stages[2]).startsWith("Offline, last seen "))
        assertEquals("Access is stopped", stages[3])
        val checking = ScreenStates.machines.copy(nodes = listOf(NodeFixtures.snapshot(NodeLive())))
        assertEquals("Checking…", (machines.of(checking).first() as NodeRow.Entry).subtitle)
        assertTrue(machines.of(MachinesUiState(nodes = emptyList())).isEmpty())
    }

    @Test
    fun machinesThatDidNotStopAreNamed() {
        val note = machines.of(ScreenStates.lists.getValue("machines-not-stopped")).filterIsInstance<NodeRow.Note>().single()
        assertTrue(note.text.startsWith("Not stopped: attic."))
        assertEquals(Tone.ERROR, note.tone)
    }

    @Test
    fun aClientOpensItsActionsAndThisPhoneIsMarked() {
        val shown = keys(ScreenStates.clients)
        val assistant = NodeFixtures.ASSISTANT_ID
        assertTrue(shown.containsAll(listOf("assistant-time", "assistant-open", "close:$assistant:t3-assistant", "revoke:$assistant")))
        assertEquals("up to 30 d", entry(ScreenStates.clients, "assistant-app").value)
        val missing = keys(ScreenStates.noAssistantApp)
        assertTrue("assistant-missing" in missing && "assistant-open" !in missing)
        assertEquals("phone, this phone", entry(ScreenStates.clients, "client:${NodeFixtures.clientId}").title)

        val self = keys(ScreenStates.clients.copy(openedClient = NodeFixtures.clientId))
        assertFalse(self.any { it.startsWith("close:") || it == "assistant-open" })
        val failed = Listing<dev.proflyder.home.feature.nodes.model.NodeClient>(isLoaded = true, problem = offline())
        assertEquals(listOf("problem"), keys(ScreenStates.clients.copy(clients = failed)))
        assertEquals(listOf("loading"), keys(ScreenStates.clients.copy(clients = Listing(isLoading = true))))
    }

    @Test
    fun theOwnerSeesTheAppOfTheAssistantAndItsLimit() =
        assertEquals("t3-assistant · up to 30 d", entry(ScreenStates.closed, "assistant").subtitle)

    @Test
    fun aClockProblemNamesItsSource() {
        val shown = ScreenStates.clocks.mapValues { (_, state) -> rows.of(state).filterIsInstance<NodeRow.Note>().single { it.key == "clock" }.text }
        assertTrue(shown.getValue("node-clock-boot").startsWith("The machine cannot read its boot clock"))
        assertTrue(shown.getValue("node-clock-date").startsWith("The date on the machine is wrong"))
        assertTrue(shown.getValue("node-clock-difference").contains("differ by 2 h"))
        assertFalse("clock" in keys(ScreenStates.closed))
    }

    @Test
    fun historyNamesTheOtherClientAnActionWasFor() {
        val targets = listOf(7, 6, 4).map { checkNotNull(entry(ScreenStates.history, "line:$it").subtitle).lines().drop(1) }
        assertEquals(listOf(listOf("Client: ${NodeFixtures.nodeId(3).take(8)}"), listOf("Client: home"), emptyList()), targets)
    }

    @Test
    fun historyMarksRefusalsAndOffersMore() {
        val refused = entry(ScreenStates.history, "line:3")
        assertEquals("Refused", refused.value)
        assertTrue(checkNotNull(refused.subtitle).endsWith("\nAccess is stopped on the machine. Unlock it there."))
        assertEquals("Opening access · T3 Code · 1 h", entry(ScreenStates.history, "line:4").title)
        assertTrue("more" in keys(ScreenStates.history))
        assertEquals(listOf("empty"), keys(ScreenStates.history.copy(history = Listing(isLoaded = true))))
        assertEquals(listOf("problem"), keys(ScreenStates.history.copy(history = Listing(isLoaded = true, problem = offline()))))
        assertEquals(listOf("loading"), keys(ScreenStates.history.copy(history = Listing(isLoading = true))))
    }

    @Test
    fun everyRefusalThePhoneCanGetHasItsOwnText() {
        val generic = setOf(
            DenyCode.DENY_CODE_UNSPECIFIED,
            DenyCode.DENY_CODE_PROTOCOL_VIOLATION,
            DenyCode.DENY_CODE_INTERNAL,
            DenyCode.DENY_CODE_TARGET_UNKNOWN,
            DenyCode.DENY_CODE_TASK_UNKNOWN,
            DenyCode.DENY_CODE_TASK_WAITS_FOR_OWNER,
            DenyCode.DENY_CODE_IDEMPOTENCY_CONFLICT,
            DenyCode.UNRECOGNIZED,
        )
        assertEquals(generic, DenyCode.entries.filter { texts.refusal(it) == R.string.nodes_refused_other }.toSet())
        HubFailure.entries.forEach { assertTrue(it.name, texts.problem(NodeProblem.Broken(it)).isNotEmpty()) }
    }

    @Test
    fun everyEnrolmentEndHasAText() {
        val ends = listOf(EnrolOutcome.NoKeys, EnrolOutcome.NotSaved, EnrolOutcome.TooManyNodes, EnrolOutcome.Refused(offline()))
        val shown = ends.map { enrol.message(EnrolUiState(error = EnrolError.Ended(it))) }.toSet()
        assertEquals(ends.size, shown.size)
        assertEquals("Connecting to the machine…", enrol.step(EnrolUiState(isWorking = true)))
        assertTrue(enrol.step(EnrolUiState(code = "1", knownName = "studio")).startsWith("studio is already added"))
    }

    @Test
    fun durationsAreRoundedToWhatAPersonReads() {
        val expected = mapOf(
            10.seconds to "1 min",
            15.minutes to "15 min",
            1.hours to "1 h",
            90.minutes to "1 h 30 min",
            1.days to "24 h",
            7.days to "7 d",
        )
        expected.forEach { (span, text) -> assertEquals(text, texts.duration(span)) }
    }

    private fun offline() = NodeProblem.Broken(HubFailure.UNREACHABLE)

    private fun keys(state: NodeUiState): List<String> = rows.of(state).map { it.key }

    private fun button(state: NodeUiState, key: String) = rows.of(state).first { it.key == key } as NodeRow.Button<NodeIntent>

    private fun entry(state: NodeUiState, key: String) = rows.of(state).first { it.key == key } as NodeRow.Entry<NodeIntent>
}
