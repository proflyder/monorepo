package dev.proflyder.home.feature.vpn.connect

import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.vpn.FakeActivation
import dev.proflyder.home.feature.vpn.FakeController
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakeForeground
import dev.proflyder.home.feature.vpn.FakePermission
import dev.proflyder.home.feature.vpn.FakeProfiles
import dev.proflyder.home.feature.vpn.FakeSettings
import dev.proflyder.home.feature.vpn.FakeSystemStarts
import dev.proflyder.home.feature.vpn.FakeTransport
import dev.proflyder.home.feature.vpn.HomeNetworkState
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnHoldState
import dev.proflyder.home.feature.vpn.VpnSettings
import dev.proflyder.home.feature.vpn.tunnel.ConnectOrigin
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class TunnelHoldTest {
    private val controller = FakeController()
    private val settings = FakeSettings(VpnSettings(autoConnect = true))
    private val environment = FakeEnvironment(HomeNetworkState.Home(setOf(1L)))
    private val permission = FakePermission()
    private val userIntent = UserVpnIntent(environment)
    private val user = UserVpnCommands(controller, userIntent)
    private val own = VpnConnection.Connected(FakeTransport.info("primary"), 0, verified = true)
    private val foreign = VpnConnection.Connected(FakeTransport.info("external", external = true), 0, verified = false)

    private fun TestScope.hold(profiles: FakeProfiles = FakeProfiles()): TunnelHold {
        val hold = TunnelHold(controller, profiles, permission, userIntent, backgroundScope)
        AutoConnectCoordinator(
            controller,
            controller,
            permission,
            settings,
            profiles,
            environment,
            FakeForeground(foreground = true),
            userIntent,
            hold,
            FakeSystemStarts(),
            AutoConnectJournal(FakeAppLogger()),
            FakeActivation(),
            backgroundScope,
        ).start()
        runCurrent()
        return hold
    }

    @Test
    fun aHoldRaisesTheTunnelAtHomeAndTheAutoPolicyLeavesItAlone() = runTest {
        val hold = hold()
        assertEquals(VpnHoldState.RELEASED, hold.state.value)

        hold.acquire()
        runCurrent()
        assertEquals(VpnHoldState.STARTING, hold.state.value)
        connectionIs(own)

        assertEquals(VpnHoldState.COVERED, hold.state.value)
        assertEquals(listOf(ConnectOrigin.HOLD), controller.origins)
        assertEquals(listOf("connect"), controller.commands)
    }

    @Test
    fun releasingAtHomeTakesTheTunnelDownAgain() = runTest {
        settings.settings.value = VpnSettings(autoConnect = false)
        val hold = hold()
        hold.acquire()
        runCurrent()
        connectionIs(own)

        hold.release()
        runCurrent()

        assertEquals(listOf("connect", "disconnect"), controller.commands)
        assertEquals(VpnHoldState.RELEASED, hold.state.value)
    }

    @Test
    fun releasingKeepsATunnelThatWasUpBeforeOrThatThePolicyWants() = runTest {
        settings.settings.value = VpnSettings(autoConnect = false)
        val hold = hold()
        user.connect()
        connectionIs(own)
        hold.acquire()
        hold.release()
        runCurrent()
        assertEquals(listOf("connect"), controller.commands)

        controller.disconnect()
        settings.settings.value = VpnSettings(autoConnect = true)
        environment.state.value = HomeNetworkState.Away(setOf(2L))
        runCurrent()
        controller.connection.value = VpnConnection.Disconnected
        hold.acquire()
        runCurrent()
        connectionIs(own)
        controller.commands.clear()
        hold.release()
        runCurrent()
        assertEquals(emptyList<String>(), controller.commands)
    }

    @Test
    fun switchingTheTunnelOffDuringAHoldIsRespectedUntilTheNextAcquire() = runTest {
        val hold = hold()
        hold.acquire()
        runCurrent()
        connectionIs(own)

        user.disconnect()
        runCurrent()
        assertEquals(VpnHoldState.SWITCHED_OFF, hold.state.value)
        assertEquals(1, controller.commands.count { it == "connect" })

        hold.acquire()
        runCurrent()
        assertEquals(2, controller.commands.count { it == "connect" })
        assertEquals(VpnHoldState.STARTING, hold.state.value)
    }

    @Test
    fun anEarlierManualOffComesBackAfterTheRelease() = runTest {
        environment.state.value = HomeNetworkState.Away(setOf(1L))
        user.disconnect()
        val hold = hold()
        hold.acquire()
        runCurrent()
        connectionIs(own)

        hold.release()
        runCurrent()

        assertEquals(TunnelWish.DOWN, userIntent.choice.value?.wish)
        assertEquals("disconnect", controller.commands.last())
        assertEquals(VpnConnection.Disconnected, controller.connection.value)
    }

    @Test
    fun aLostTunnelIsReportedAndRaisedOnlyByAnotherAcquire() = runTest {
        val hold = hold()
        hold.acquire()
        runCurrent()
        connectionIs(own)
        connectionIs(VpnConnection.Disconnected)
        assertEquals(VpnHoldState.UNAVAILABLE, hold.state.value)
        assertEquals(1, controller.commands.size)

        hold.acquire()
        runCurrent()
        assertEquals(2, controller.commands.size)
    }

    @Test
    fun noHandshakeAnotherVpnAndAMissingPermissionAreToldApart() = runTest {
        val hold = hold()
        hold.acquire()
        runCurrent()
        connectionIs(VpnConnection.NotNeededAtHome)
        assertEquals(VpnHoldState.UNAVAILABLE, hold.state.value)
        connectionIs(foreign)
        assertEquals(VpnHoldState.OTHER_VPN, hold.state.value)
        permission.allowed = false
        connectionIs(VpnConnection.Disconnected)
        assertEquals(VpnHoldState.PERMISSION_NEEDED, hold.state.value)
    }

    @Test
    fun withoutAProfileThereIsNoCover() = runTest {
        val hold = hold(FakeProfiles(profile = null))
        hold.acquire()
        runCurrent()

        assertEquals(VpnHoldState.UNAVAILABLE, hold.state.value)
        assertEquals(emptyList<String>(), controller.commands)
    }

    private fun TestScope.connectionIs(connection: VpnConnection) {
        controller.connection.value = connection
        runCurrent()
    }
}
