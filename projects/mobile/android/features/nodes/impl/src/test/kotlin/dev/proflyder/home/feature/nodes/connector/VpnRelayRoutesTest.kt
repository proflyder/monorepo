package dev.proflyder.home.feature.nodes.connector

import dev.proflyder.home.core.hub.connector.RelayPath
import dev.proflyder.home.core.model.VpnProtocolId
import dev.proflyder.home.feature.vpn.HomeNetworkState
import dev.proflyder.home.feature.vpn.NetworkEnvironment
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnController
import dev.proflyder.home.feature.vpn.VpnTraffic
import dev.proflyder.home.feature.vpn.VpnTransportInfo
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class VpnRelayRoutesTest {
    private class FakeVpn : VpnController {
        val commands = CopyOnWriteArrayList<String>()
        override val connection = MutableStateFlow<VpnConnection>(VpnConnection.Disconnected)
        override val traffic = flowOf<VpnTraffic?>(null)

        override fun availableTransports(): List<VpnTransportInfo> = emptyList()

        override fun connect() {
            commands += "connect"
        }

        override fun connectVia(transport: VpnProtocolId) {
            commands += "connectVia"
        }

        override fun reconnect() {
            commands += "reconnect"
        }

        override fun disconnect() {
            commands += "disconnect"
        }
    }

    private val vpn = FakeVpn()
    private val network = MutableStateFlow<HomeNetworkState>(HomeNetworkState.Unknown)
    private val environment = object : NetworkEnvironment {
        override val state = network
    }
    private val scope = CoroutineScope(Dispatchers.Unconfined)
    private val routes = VpnRelayRoutes(environment, vpn, scope)
    private val transport = VpnTransportInfo(VpnProtocolId("wireguard"), 0, external = false)
    private val connected = VpnConnection.Connected(transport, 0, verified = true)

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun onlyAwayFromHomeTheVpnDecides() {
        val away = HomeNetworkState.Away(setOf(1L))
        assertRoutes(away, RelayRoute.VPN_OFF, RelayRoute.VPN_STARTING, RelayRoute.OPEN)
        listOf(HomeNetworkState.Home(setOf(1L)), HomeNetworkState.Unknown)
            .forEach { assertRoutes(it, RelayRoute.OPEN, RelayRoute.OPEN, RelayRoute.OPEN) }
        assertRoutes(HomeNetworkState.Offline, RelayRoute.NO_NETWORK, RelayRoute.NO_NETWORK, RelayRoute.NO_NETWORK)
        assertTrue(vpn.commands.isEmpty())
    }

    private fun assertRoutes(state: HomeNetworkState, vararg expected: RelayRoute) {
        network.value = state
        val seen = listOf(VpnConnection.Disconnected, VpnConnection.Connecting(transport), connected).map(::routeWith)
        assertEquals(expected.toList(), seen)
    }

    private fun routeWith(connection: VpnConnection): RelayRoute {
        vpn.connection.value = connection
        assertEquals(routes.current, runBlocking { routes.changes.first() })
        return routes.current
    }

    @Test
    fun thePathFollowsTheTunnel() {
        assertEquals(RelayPath.DIRECT, routes.paths.value)
        vpn.connection.value = connected
        assertEquals(RelayPath.TUNNEL, routes.paths.value)
        vpn.connection.value = VpnConnection.Disconnected
        assertEquals(RelayPath.DIRECT, routes.paths.value)
    }
}
