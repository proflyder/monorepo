package dev.proflyder.home.feature.nodes.connector

import dev.proflyder.home.core.hub.connector.RelayPath
import dev.proflyder.home.feature.vpn.HomeNetworkState
import dev.proflyder.home.feature.vpn.NetworkEnvironment
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnController
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn

internal enum class RelayRoute {
    OPEN,
    VPN_STARTING,
    VPN_OFF,
    NO_NETWORK,
}

internal interface RelayRoutes {
    val paths: StateFlow<RelayPath>

    val current: RelayRoute

    val changes: Flow<RelayRoute>
}

@SingleIn(AppScope::class)
@Inject
internal class VpnRelayRoutes(
    private val environment: NetworkEnvironment,
    private val vpn: VpnController,
    scope: CoroutineScope,
) : RelayRoutes {
    override val paths: StateFlow<RelayPath> = vpn.connection.map(::pathOver)
        .stateIn(scope, SharingStarted.Eagerly, pathOver(vpn.connection.value))

    override val current: RelayRoute get() = routeOf(environment.state.value, vpn.connection.value)

    override val changes: Flow<RelayRoute> = combine(environment.state, vpn.connection, ::routeOf).distinctUntilChanged()

    private fun pathOver(connection: VpnConnection): RelayPath = when (connection) {
        is VpnConnection.Connected -> RelayPath.TUNNEL
        else -> RelayPath.DIRECT
    }

    private fun routeOf(network: HomeNetworkState, connection: VpnConnection): RelayRoute = when (network) {
        is HomeNetworkState.Away -> routeAway(connection)
        HomeNetworkState.Offline -> RelayRoute.NO_NETWORK
        is HomeNetworkState.Home, HomeNetworkState.Unknown -> RelayRoute.OPEN
    }

    private fun routeAway(connection: VpnConnection): RelayRoute = when (connection) {
        is VpnConnection.Connected -> RelayRoute.OPEN
        is VpnConnection.Connecting -> RelayRoute.VPN_STARTING
        else -> RelayRoute.VPN_OFF
    }
}
