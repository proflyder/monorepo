package dev.proflyder.home.feature.vpn.presentation

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import dev.proflyder.home.feature.vpn.FakeClock
import dev.proflyder.home.feature.vpn.FakeController
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakePermission
import dev.proflyder.home.feature.vpn.FakeProfiles
import dev.proflyder.home.feature.vpn.FakeSettings
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.connect.UserVpnCommands
import dev.proflyder.home.feature.vpn.connect.UserVpnIntent
import dev.proflyder.home.feature.vpn.data.VpnCertificateStore
import dev.proflyder.home.feature.vpn.data.VpnSecretBox
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class VpnViewModelTest {
    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun theFallbackStateIsLeftWithDisconnect() = runTest(UnconfinedTestDispatcher()) {
        val controller = FakeController()
        controller.connection.value = VpnConnection.FallbackRequired(emptyList())
        val environment = FakeEnvironment()
        val settings = FakeSettings()
        val profiles = FakeProfiles()
        val commands = UserVpnCommands(controller, UserVpnIntent(environment))
        val application = RuntimeEnvironment.getApplication()
        val store = PreferenceDataStoreFactory.create(scope = backgroundScope) { File(application.filesDir, "vpn.preferences_pb") }
        val certificates = VpnCertificateStore(application, store, VpnSecretBox { error("unused") }, settings)
        val viewModel = VpnViewModel(
            controller,
            settings,
            FakePermission(),
            VpnProfileActions(controller, profiles, certificates, commands),
            commands,
            VpnStateFeed(controller, profiles, settings, environment, FakeClock),
        )
        viewModel.visibility.started()
        runCurrent()

        viewModel.dispatch(VpnIntent.ToggleConnection)

        viewModel.visibility.stopped()
        assertEquals(listOf("disconnect"), controller.commands)
        assertEquals(VpnConnection.Disconnected, controller.connection.value)
    }
}
