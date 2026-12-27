package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.AuditAction
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.ASSISTANT_APP_ID
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.access.NodeLive
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.identity.ApprovalKeyState
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.proflyder.home.feature.nodes.model.ClockTrouble
import dev.proflyder.home.feature.nodes.model.HistoryLine
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeProblem
import kotlin.time.Duration.Companion.hours

internal object ScreenStates {
    const val NOW = 1_766_600_000_000L
    private val offline = NodeProblem.Broken(HubFailure.UNREACHABLE)
    private val seen = NodeFixtures.record().copy(seenAtMillis = NOW - 3 * HOUR * 1_000L)
    private val granted = NodeFixtures.reading(
        grants = listOf(
            NodeFixtures.grant(HOUR * 3 / 2),
            NodeFixtures.assistantGrant(),
        ),
    )

    val session = AccessSession(
        key = SessionKey(NodeFixtures.nodeId(), T3_APP_ID),
        nodeName = "studio",
        address = "http://127.0.0.2:42100",
        deadlineNanos = HOUR * NodeFixtures.SECOND_NANOS,
        link = SessionLink.LISTENING,
    )

    val closed = page(NodeLive(reading = NodeFixtures.reading()))
    val open = page(NodeLive(reading = granted)).copy(session = session, phoneApp = StockAppState.READY)
    val twoApps = page(
        NodeLive(reading = NodeFixtures.reading(apps = listOf(app(T3_APP_ID), app("terminal").copy(isRunning = false)))),
    )
    val awayWithoutVpn = open.copy(route = RelayRoute.VPN_OFF)
    val vpnStarting = open.copy(route = RelayRoute.VPN_STARTING)
    val noNetwork = open.copy(route = RelayRoute.NO_NETWORK)
    val stranger = open.copy(session = session.copy(hasStranger = true, problem = offline))
    val addressTaken = open.copy(session = session.copy(link = SessionLink.ADDRESS_TAKEN))
    val noPhoneApp = open.copy(phoneApp = StockAppState.UNTRUSTED)
    val offlinePage = closed.copy(node = NodeFixtures.snapshot(NodeLive(problem = offline), seen))
    val nodeOffline = open.copy(
        node = NodeFixtures.snapshot(NodeLive(reading = granted, problem = NodeProblem.Broken(HubFailure.NODE_OFFLINE)), seen),
        session = session.copy(problem = NodeProblem.Broken(HubFailure.NODE_OFFLINE)),
    )
    val locked = page(NodeLive(reading = NodeFixtures.reading(isLocked = true)))
    val lostKey = page(NodeLive(reading = NodeFixtures.reading(), approvalKey = ApprovalKeyState.INVALIDATED))
    val clocks = mapOf(
        "node-clock-boot" to ClockTrouble.NodeBootClock,
        "node-clock-date" to ClockTrouble.NodeDate,
        "node-clock-difference" to ClockTrouble.Difference(2.hours),
    ).mapValues { (_, trouble) -> page(NodeLive(reading = NodeFixtures.reading().copy(clock = trouble))) }
    val removed = page(NodeLive(problem = NodeProblem.Refused(DenyCode.DENY_CODE_NOT_ENROLLED)))

    val clients = open.copy(
        tab = NodeTab.CLIENTS,
        openedClient = NodeFixtures.ASSISTANT_ID,
        clients = Listing(
            items = listOf(
                NodeClient(NodeFixtures.clientId, "phone", Role.ROLE_OWNER, NOW - 60_000),
                NodeClient(NodeFixtures.ASSISTANT_ID, "home", Role.ROLE_ASSISTANT, NOW - 48L * HOUR * 1_000),
                NodeClient(NodeFixtures.nodeId(3), "tablet", Role.ROLE_VIEWER, 0),
            ),
            isLoaded = true,
        ),
    )

    val closedAssistant = clients.copy(node = NodeFixtures.snapshot())

    val oldAssistant = clients.copy(
        node = NodeFixtures.snapshot(
            NodeLive(reading = NodeFixtures.reading().copy(assistantApps = listOf(NodeApp(ASSISTANT_APP_ID, true, 24 * HOUR)))),
        ),
    )

    val noAssistantApp = clients.copy(
        node = NodeFixtures.snapshot(NodeLive(reading = NodeFixtures.reading().copy(assistantApps = emptyList()))),
    )

    val history = open.copy(
        tab = NodeTab.HISTORY,
        history = Listing(
            items = listOf(
                line(7, AuditAction.AUDIT_ACTION_REVOKE_CLIENT, 0).copy(appId = "", targetClientId = NodeFixtures.nodeId(3)),
                line(6, AuditAction.AUDIT_ACTION_OPEN_GRANT, 0)
                    .copy(appId = ASSISTANT_APP_ID, targetClientId = NodeFixtures.ASSISTANT_ID),
                line(5, AuditAction.AUDIT_ACTION_OPEN_APP, 0),
                line(4, AuditAction.AUDIT_ACTION_OPEN_GRANT, HOUR).copy(targetClientId = NodeFixtures.clientId),
                line(3, AuditAction.AUDIT_ACTION_OPEN_GRANT, HOUR).copy(isAllowed = false, denial = DenyCode.DENY_CODE_LOCKED),
                line(2, AuditAction.AUDIT_ACTION_UNLOCK, 0).copy(clientName = "", appId = ""),
                line(1, AuditAction.AUDIT_ACTION_ENROL, 0).copy(appId = ""),
            ),
            isLoaded = true,
            next = 1,
        ),
        clients = Listing(items = clients.clients.items.dropLast(1), isLoaded = true),
    )

    val pages: Map<String, NodeUiState> = mapOf(
        "node-closed" to closed,
        "node-open" to open,
        "node-two-apps" to twoApps,
        "node-away-vpn-off" to awayWithoutVpn,
        "node-away-vpn-off-closed" to closed.copy(route = RelayRoute.VPN_OFF),
        "node-away-vpn-starting" to vpnStarting,
        "node-no-network" to noNetwork,
        "node-machine-offline" to nodeOffline,
        "node-stranger" to stranger,
        "node-address-taken" to addressTaken,
        "node-untrusted-app" to noPhoneApp,
        "node-offline" to offlinePage,
        "node-locked" to locked,
        "node-lost-key" to lostKey,
        "node-removed" to removed,
        "node-clients" to clients,
        "node-history" to history,
        "node-clients-assistant-closed" to closedAssistant,
        "node-clients-old-node" to oldAssistant,
        "node-clients-no-app" to noAssistantApp,
    ) + clocks

    val machines = MachinesUiState(
        nodes = listOf(
            NodeFixtures.snapshot(NodeLive(reading = granted)),
            NodeFixtures.snapshot(NodeLive(reading = NodeFixtures.reading("laptop")), NodeFixtures.record(2, "laptop")),
            NodeFixtures.snapshot(NodeLive(problem = offline), seen.copy(id = NodeFixtures.nodeId(3), name = "attic")),
            NodeFixtures.snapshot(NodeLive(reading = NodeFixtures.reading("server", isLocked = true)), NodeFixtures.record(4, "server")),
        ),
        nowMillis = NOW,
    )

    val lists: Map<String, MachinesUiState> = mapOf(
        "machines" to machines,
        "machines-not-stopped" to machines.copy(notStopped = listOf("attic")),
        "machines-empty" to MachinesUiState(nodes = emptyList(), nowMillis = NOW),
    )

    private val filled = EnrolUiState(invite = "agenthub1:CiCZIhlC6JCAKUGq0J8c80L0M4O3WXWB")
    private val refused = EnrolOutcome.Refused(NodeProblem.Refused(DenyCode.DENY_CODE_ENROLMENT_REFUSED))

    val enrolments: Map<String, EnrolUiState> = mapOf(
        "enrol-empty" to EnrolUiState(),
        "enrol-code" to filled.copy(isWorking = true, code = "55047026"),
        "enrol-replace-key" to filled.copy(isWorking = true, code = "55047026", knownName = "studio"),
        "enrol-refused" to filled.copy(error = EnrolError.Ended(refused)),
        "enrol-lost" to EnrolUiState(error = EnrolError.Ended(EnrolOutcome.ConnectionLost)),
        "enrol-expired" to EnrolUiState(error = EnrolError.Ended(EnrolOutcome.Expired)),
        "enrol-unsupported" to EnrolUiState(support = PhoneSupport.NO_BIOMETRIC),
    )

    fun page(live: NodeLive) = NodeUiState(node = NodeFixtures.snapshot(live), nowMillis = NOW, phoneApp = StockAppState.READY)

    private fun app(id: String) = NodeApp(id, isRunning = true, maxSeconds = 8 * HOUR)

    private fun line(sequence: Long, action: AuditAction, seconds: Int) =
        HistoryLine(sequence, NOW - (8 - sequence) * 600_000, "phone", T3_APP_ID, action, true, DenyCode.DENY_CODE_UNSPECIFIED, seconds, NodeFixtures.clientId)
}
