package dev.proflyder.home.feature.vpn.tunnel

import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import dev.proflyder.home.core.runtime.AppGraphHolder
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.vpn.FakeController
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakeTransport
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnInjector
import dev.proflyder.home.feature.vpn.connect.UserVpnCommands
import dev.proflyder.home.feature.vpn.connect.UserVpnIntent
import dev.proflyder.home.feature.vpn.impl.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = VpnTestApplication::class)
class VpnStatusServiceTest {
    private val application = RuntimeEnvironment.getApplication() as VpnTestApplication
    private val controller = application.controller
    private val transport = FakeTransport.info("wireguard").copy(labelRes = R.string.vpn_channel_name)

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun aConnectedTunnelShowsItsTransportWithoutAFrozenDuration() {
        controller.connection.value = VpnConnection.Connecting(transport)
        val service = Robolectric.buildService(VpnStatusService::class.java).create().startCommand(0, 1).get()

        controller.connection.value = VpnConnection.Connected(transport, sinceMillis = 1_000, verified = true)

        val shown = shadowOf(application.getSystemService(NotificationManager::class.java)).getNotification(VpnNotifications.NOTIFICATION_ID)
        assertEquals(application.getString(R.string.vpn_channel_name), shown.extras.getString(Notification.EXTRA_TEXT))
        assertFalse(shadowOf(service).isStoppedBySelf)
    }

    @Test
    fun theDisconnectActionStopsTheTunnelAndADownTunnelStopsTheService() {
        controller.connection.value = VpnConnection.Connected(transport, sinceMillis = 1_000, verified = true)
        val running = Robolectric.buildService(VpnStatusService::class.java).create().startCommand(0, 1)

        running.get().onStartCommand(Intent(VpnStatusService.ACTION_DISCONNECT), 0, 2)

        assertEquals(listOf("disconnect"), controller.commands)
        assertTrue(shadowOf(running.get()).isStoppedBySelf)
    }
}

internal class VpnTestApplication : Application(), AppGraphHolder {
    val controller = FakeController()

    override val appGraph: Any = object : VpnInjector {
        override fun inject(service: VpnTileService) = Unit

        override fun inject(service: VpnStatusService) {
            service.controller = controller
            service.commands = UserVpnCommands(controller, UserVpnIntent(FakeEnvironment()))
            service.notificationPermission = granted
            service.accent = accent
        }
    }

    private val granted = object : NotificationPermission {
        override fun granted(): Boolean = true
    }

    private val accent = object : NotificationAccent {
        override fun color(): Int = 0
    }
}
