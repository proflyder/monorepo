package dev.proflyder.home.feature.nodes.presentation

import android.content.Intent
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.DeliveredWhenStarted
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.model.HistoryLine
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.vpn.VpnHoldState
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes

internal enum class NodeTab {
    ACCESS,
    CLIENTS,
    HISTORY,
}

internal enum class NodeWork {
    NONE,
    OPENING,
    CLOSING,
    STOPPING,
    FOR_CLIENT,
    CLOSING_CLIENT,
    REVOKING,
}

internal data class Listing<T>(
    val items: List<T> = emptyList(),
    val isLoading: Boolean = false,
    val isLoaded: Boolean = false,
    val problem: NodeProblem? = null,
    val next: Long = 0,
)

internal data class NodeUiState(
    val node: NodeSnapshot? = null,
    val tab: NodeTab = NodeTab.ACCESS,
    val chosenApp: String? = null,
    val seconds: Int = GrantTimes.DEFAULT,
    val assistantSeconds: Int = GrantTimes.ASSISTANT_DEFAULT,
    val work: NodeWork = NodeWork.NONE,
    val session: AccessSession? = null,
    val hold: VpnHoldState = VpnHoldState.RELEASED,
    val phoneApp: StockAppState = StockAppState.UNKNOWN,
    val clients: Listing<NodeClient> = Listing(),
    val openedClient: String? = null,
    val history: Listing<HistoryLine> = Listing(),
    val isPulled: Boolean = false,
    val nowNanos: Long = 0,
    val nowMillis: Long = 0,
) {
    val app: NodeApp? get() = node?.apps?.let { apps -> apps.firstOrNull { it.id == chosenApp } ?: apps.firstOrNull() }

    val grant: NodeGrant? get() = app?.let { node?.ownGrant(it.id, nowNanos) }

    val times: List<Int> get() = GrantTimes.upTo(app?.maxSeconds ?: 0)

    val chosenTime: Int? get() = times.lastOrNull { it <= seconds } ?: times.firstOrNull()

    val assistantApp: NodeApp? get() = node?.live?.reading?.assistantApps?.firstOrNull()

    val assistantTimes: List<Int> get() = GrantTimes.assistantUpTo(assistantApp?.maxSeconds ?: 0)

    val chosenAssistantTime: Int?
        get() = assistantTimes.lastOrNull { it <= assistantSeconds } ?: assistantTimes.firstOrNull()

    val isFree: Boolean get() = work == NodeWork.NONE

    val canOpenApp: Boolean
        get() = phoneApp == StockAppState.READY && hold == VpnHoldState.COVERED && session?.isListening == true
}

internal object GrantTimes {
    private val OWN = listOf(15.minutes, 1.hours, 4.hours, 8.hours).map { it.inWholeSeconds.toInt() }
    private val ASSISTANT = listOf(1.days, 7.days, 30.days).map { it.inWholeSeconds.toInt() }
    val DEFAULT = 1.hours.inWholeSeconds.toInt()
    val ASSISTANT_DEFAULT = 7.days.inWholeSeconds.toInt()

    fun upTo(maximum: Int): List<Int> = fitting(OWN, maximum)

    fun assistantUpTo(maximum: Int): List<Int> = fitting(ASSISTANT, maximum)

    private fun fitting(offered: List<Int>, maximum: Int): List<Int> {
        val fitting = offered.filter { it <= maximum }
        val isBetween = maximum in 1 until offered.last() && maximum !in fitting
        return if (isBetween) fitting + maximum else fitting
    }
}

internal sealed interface NodeIntent {
    data object Refresh : NodeIntent
    data class ShowTab(val tab: NodeTab) : NodeIntent
    data class ChooseApp(val appId: String) : NodeIntent
    data class ChooseTime(val seconds: Int) : NodeIntent
    data class ChooseAssistantTime(val seconds: Int) : NodeIntent
    data object OpenAccess : NodeIntent
    data object RenewAccess : NodeIntent
    data object CloseAccess : NodeIntent
    data object RestartConnector : NodeIntent
    data object LaunchApp : NodeIntent
    data object CopyAddress : NodeIntent
    data object OpenVpn : NodeIntent
    data object EnrolAgain : NodeIntent
    data object AskStop : NodeIntent
    data object Stop : NodeIntent
    data object AskForget : NodeIntent
    data object Forget : NodeIntent
    data class ToggleClient(val clientId: String) : NodeIntent
    data class OpenForClient(val clientId: String) : NodeIntent
    data class CloseForClient(val clientId: String, val appId: String) : NodeIntent
    data class AskRevoke(val client: NodeClient) : NodeIntent
    data class Revoke(val clientId: String) : NodeIntent
    data object MoreHistory : NodeIntent
    data class Signed(val result: DeviceSignatureResult) : NodeIntent
}

internal sealed interface NodeEvent {
    data class Sign(val prompt: SignaturePrompt) : NodeEvent
    data object DismissPrompt : NodeEvent, DeliveredWhenStarted
    data class Failure(val problem: NodeProblem) : NodeEvent
    data class Message(val text: Int) : NodeEvent
    data class OpenRoute(val route: Route) : NodeEvent
    data class Launch(val intent: Intent) : NodeEvent
    data class Copy(val address: String) : NodeEvent
    data object ConfirmStop : NodeEvent
    data object ConfirmForget : NodeEvent
    data class ConfirmRevoke(val client: NodeClient) : NodeEvent
}

private val AccessSession.isListening: Boolean
    get() = link == SessionLink.LISTENING

internal typealias Row = NodeRow<NodeIntent>
