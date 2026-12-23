package dev.proflyder.home.feature.vpn.tunnel

import dev.proflyder.home.core.model.VpnProtocolId
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.vpn.FakeClock
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakePermission
import dev.proflyder.home.feature.vpn.FakeProfiles
import dev.proflyder.home.feature.vpn.FakeSettings
import dev.proflyder.home.feature.vpn.FakeTransport
import dev.proflyder.home.feature.vpn.Handshake
import dev.proflyder.home.feature.vpn.HomeNetworkState
import dev.proflyder.home.feature.vpn.VpnConnectProblem
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnSamples
import dev.proflyder.home.feature.vpn.transport.VpnTransportChain
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ChainVpnControllerTest {
    private val away = FakeEnvironment(HomeNetworkState.Away(setOf(1L)))

    private fun profileWith(vararg ids: String) = FakeProfiles(
        VpnSamples.profile.copy(transports = ids.associate { VpnProtocolId(it) to VpnSamples.wireGuard }),
    )

    private fun controller(
        scope: CoroutineScope,
        transports: List<FakeTransport>,
        profiles: FakeProfiles,
        environment: FakeEnvironment = away,
        permission: FakePermission = FakePermission(),
    ) = ChainVpnController(
        VpnTransportChain(transports.toSet()),
        profiles,
        FakeSettings(),
        environment,
        permission,
        FakeClock,
        FakeAppLogger(),
        scope,
    ).also { it.start() }

    @Test
    fun aThirdTransportJoinsTheChainWithoutChangesToTheController() = runTest {
        val silent = FakeTransport("primary", order = 0, handshake = Handshake.SILENT)
        val third = FakeTransport("third", order = 5, handshake = Handshake.ANSWERS)
        val vpn = controller(backgroundScope, listOf(third, silent), profileWith("primary", "third"))
        vpn.connect()
        runCurrent()
        assertEquals(VpnConnection.Connecting(silent.info), vpn.connection.value)
        advanceTimeBy(silent.handshakeTimeout.inWholeMilliseconds + 1)
        runCurrent()
        assertEquals(VpnConnection.Connected(third.info, FakeClock.wallMillis(), verified = true), vpn.connection.value)
        assertEquals(1, silent.downs)
    }

    @Test
    fun silentChainOffersOnlyExternalFallbacksAwayAndNothingAtHome() = runTest {
        val silent = FakeTransport("primary", order = 0, handshake = Handshake.SILENT)
        val external = FakeTransport("external", order = 9, handshake = Handshake.ANSWERS, external = true)
        val awayVpn = controller(backgroundScope, listOf(silent, external), profileWith("primary", "external"))
        awayVpn.connect()
        settle()
        assertEquals(VpnConnection.FallbackRequired(listOf(external.info)), awayVpn.connection.value)
        assertEquals(0, external.requests.size)

        val home = FakeEnvironment(HomeNetworkState.Home(setOf(1L)))
        val homeVpn = controller(backgroundScope, listOf(silent), profileWith("primary"), home)
        homeVpn.connect()
        settle()
        assertEquals(VpnConnection.NotNeededAtHome, homeVpn.connection.value)
    }

    @Test
    fun externalTransportStartsOnlyOnRequestAndIsReportedUnverified() = runTest {
        val external = FakeTransport("external", order = 9, handshake = Handshake.ANSWERS, external = true)
        val vpn = controller(backgroundScope, listOf(external), profileWith("external"))
        vpn.connectVia(external.info.id)
        runCurrent()
        assertEquals(VpnConnection.Connected(external.info, FakeClock.wallMillis(), verified = false), vpn.connection.value)
    }

    @Test
    fun commandsRunInOrderSoADisconnectDuringConnectWins() = runTest {
        val silent = FakeTransport("primary", order = 0, handshake = Handshake.SILENT)
        val vpn = controller(backgroundScope, listOf(silent), profileWith("primary"))
        vpn.connect()
        runCurrent()
        vpn.connect()
        vpn.disconnect()
        settle()
        assertEquals(VpnConnection.Disconnected, vpn.connection.value)
        assertEquals(1, silent.requests.size)
        assertEquals(1, silent.downs)
    }

    @Test
    fun aDisconnectWhileTheTunnelStartsTakesItDown() = runTest {
        val slow = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        slow.starting = CompletableDeferred()
        val vpn = controller(backgroundScope, listOf(slow), profileWith("primary"))
        vpn.connect()
        runCurrent()
        assertEquals(1, slow.requests.size)
        vpn.disconnect()
        runCurrent()
        assertEquals(1, slow.downs)
        assertEquals(VpnConnection.Disconnected, vpn.connection.value)
    }

    @Test
    fun aTunnelDroppedByTheSystemIsReportedAndCanStartAgain() = runTest {
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        val vpn = controller(backgroundScope, listOf(primary), profileWith("primary"))
        vpn.connect()
        runCurrent()
        primary.dropBySystem()
        runCurrent()
        assertEquals(VpnConnection.Disconnected, vpn.connection.value)
        vpn.connect()
        runCurrent()
        assertEquals(2, primary.requests.size)
    }

    @Test
    fun aLaunchSettlesOnConnectionOnFailureAndWhenAlreadyConnected() = runTest {
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        val vpn = controller(backgroundScope, listOf(primary), profileWith("primary"))
        vpn.launchAndSettle(ConnectOrigin.USER)
        assertEquals(VpnConnection.Connected(primary.info, FakeClock.wallMillis(), verified = true), vpn.connection.value)
        vpn.launchAndSettle(ConnectOrigin.USER)
        assertEquals(1, primary.requests.size)

        val noProfile = controller(backgroundScope, listOf(primary), FakeProfiles(null))
        noProfile.launchAndSettle(ConnectOrigin.USER)
        assertEquals(VpnConnection.Failed(VpnConnectProblem.NO_PROFILE), noProfile.connection.value)
        assertEquals(0L, currentTime)
    }

    @Test
    fun networkChangeRestartsATransportThatAsksForIt() = runTest {
        val environment = FakeEnvironment(HomeNetworkState.Away(setOf(1L)))
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS, restartOnNetworkChange = true)
        val vpn = controller(backgroundScope, listOf(primary), profileWith("primary"), environment)
        vpn.connect()
        runCurrent()
        environment.state.value = HomeNetworkState.Home(setOf(2L))
        runCurrent()
        assertEquals(listOf(false, true), primary.requests.map { it.atHome })
        assertEquals(VpnConnection.Connected(primary.info, FakeClock.wallMillis(), verified = true), vpn.connection.value)
    }

    @Test
    fun missingPermissionOrProfileFailsWithoutStartingATunnel() = runTest {
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        val noPermission = controller(backgroundScope, listOf(primary), profileWith("primary"), permission = FakePermission(false))
        noPermission.connect()
        runCurrent()
        assertEquals(VpnConnection.Failed(VpnConnectProblem.PERMISSION), noPermission.connection.value)
        val noProfile = controller(backgroundScope, listOf(primary), FakeProfiles(null))
        noProfile.connect()
        runCurrent()
        assertEquals(VpnConnection.Failed(VpnConnectProblem.NO_PROFILE), noProfile.connection.value)
        assertEquals(0, primary.requests.size)
    }

    @Test
    fun anAutomaticStartAtHomeOrInAnUnknownNetworkIsSkipped() = runTest {
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        val home = FakeEnvironment(HomeNetworkState.Home(setOf(1L)))
        controller(backgroundScope, listOf(primary), profileWith("primary"), home).launch(ConnectOrigin.AUTO_POLICY)
        settle()
        val unknown = controller(backgroundScope, listOf(primary), profileWith("primary"), FakeEnvironment())
        unknown.launch(ConnectOrigin.AUTO_POLICY)
        settle()
        assertEquals(VpnConnection.Disconnected, unknown.connection.value)
        assertEquals(0, primary.requests.size)
    }

    @Test
    fun aUserStartWaitsForTheEnvironmentAndUsesTheHomeEndpointAtHome() = runTest {
        val environment = FakeEnvironment()
        val primary = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS)
        val vpn = controller(backgroundScope, listOf(primary), profileWith("primary"), environment)
        vpn.connect()
        advanceTimeBy(4_000)
        environment.state.value = HomeNetworkState.Home(setOf(1L))
        runCurrent()
        assertEquals(listOf(true), primary.requests.map { it.atHome })
    }

    @Test
    fun aSilentUserStartAwayOffersFallbackButAnAutomaticStartEndsQuietly() = runTest {
        val environment = FakeEnvironment(HomeNetworkState.Away(setOf(1L)))
        val silent = FakeTransport("primary", order = 0, handshake = Handshake.SILENT)
        val user = controller(backgroundScope, listOf(silent), profileWith("primary"), environment)
        user.connect()
        settle()
        assertEquals(VpnConnection.FallbackRequired(emptyList()), user.connection.value)

        val auto = controller(backgroundScope, listOf(silent), profileWith("primary"), environment)
        auto.launch(ConnectOrigin.AUTO_POLICY)
        settle()
        assertEquals(VpnConnection.Disconnected, auto.connection.value)

        val home = FakeEnvironment(HomeNetworkState.Home(setOf(1L)))
        val flaky = FakeTransport("primary", order = 0, handshake = Handshake.ANSWERS, restartOnNetworkChange = true)
        val vpn = controller(backgroundScope, listOf(flaky), profileWith("primary"), home)
        vpn.connect()
        runCurrent()
        flaky.handshake = Handshake.SILENT
        home.state.value = HomeNetworkState.Away(setOf(2L))
        settle()
        assertEquals(VpnConnection.Disconnected, vpn.connection.value)
    }

    @Test
    fun aFailureAfterTheNetworkTurnedOutToBeHomeIsNotReported() = runTest {
        val environment = FakeEnvironment(HomeNetworkState.Away(setOf(1L)))
        val silent = FakeTransport("primary", order = 0, handshake = Handshake.SILENT)
        val vpn = controller(backgroundScope, listOf(silent), profileWith("primary"), environment)
        vpn.connect()
        runCurrent()
        environment.state.value = HomeNetworkState.Home(setOf(1L))
        settle()
        assertEquals(VpnConnection.NotNeededAtHome, vpn.connection.value)
    }

    private fun TestScope.settle() {
        advanceTimeBy(SETTLE_MILLIS)
        runCurrent()
    }

    private companion object {
        const val SETTLE_MILLIS = 60_000L
    }
}
