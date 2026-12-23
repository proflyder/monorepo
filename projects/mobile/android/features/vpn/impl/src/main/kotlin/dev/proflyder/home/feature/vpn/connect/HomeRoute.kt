package dev.proflyder.home.feature.vpn.connect

import dev.proflyder.home.core.network.RouteCondition
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnController
import dev.proflyder.home.feature.vpn.tunnel.TunnelSwitch
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow

internal enum class HomeRoute {
    READY,
    CHECKING,
    CONNECTING,
}

internal fun routeOpen(route: HomeRoute, connection: VpnConnection, switching: Boolean): Boolean =
    route == HomeRoute.READY && connection !is VpnConnection.Connecting && !switching

@Inject
internal class VpnRouteCondition(
    private val coordinator: Lazy<AutoConnectCoordinator>,
    private val controller: Lazy<VpnController>,
    private val switch: Lazy<TunnelSwitch>,
) : RouteCondition {
    override val tunnel: Boolean = true

    override val ready: Flow<Boolean> = flow {
        emitAll(combine(coordinator.value.route, controller.value.connection, switch.value.switching, ::routeOpen))
    }.distinctUntilChanged()
}
