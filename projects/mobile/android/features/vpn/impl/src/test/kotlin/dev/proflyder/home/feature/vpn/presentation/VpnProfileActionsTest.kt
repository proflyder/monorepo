package dev.proflyder.home.feature.vpn.presentation

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import dev.proflyder.home.feature.vpn.FakeController
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakeProfiles
import dev.proflyder.home.feature.vpn.FakeSettings
import dev.proflyder.home.feature.vpn.VpnProfiles
import dev.proflyder.home.feature.vpn.connect.UserVpnCommands
import dev.proflyder.home.feature.vpn.connect.UserVpnIntent
import dev.proflyder.home.feature.vpn.data.VpnCertificateStore
import dev.proflyder.home.feature.vpn.data.VpnSecretBox
import java.io.File
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class VpnProfileActionsTest {
    private val controller = FakeController()

    @Test
    fun theServerIsAskedToForgetThePhoneWhileTheTunnelIsStillUp() = runTest(UnconfinedTestDispatcher()) {
        val stored = FakeProfiles()
        val commandsAtRequest = mutableListOf<List<String>>()
        val profiles = object : VpnProfiles by stored {
            override suspend fun forget(): Boolean = commandsAtRequest.add(controller.commands.toList())
        }

        assertEquals(VpnNotice.FORGOTTEN, actions(profiles).forget())

        assertEquals(listOf(emptyList<String>()), commandsAtRequest)
        assertEquals(listOf("disconnect"), controller.commands)
    }

    @Test
    fun aFailedForgetKeepsTheTunnel() = runTest(UnconfinedTestDispatcher()) {
        assertNull(actions(FakeProfiles().apply { forgets = false }).forget())

        assertEquals(emptyList<String>(), controller.commands)
    }

    private fun TestScope.actions(profiles: VpnProfiles): VpnProfileActions {
        val application = RuntimeEnvironment.getApplication()
        val store = PreferenceDataStoreFactory.create(scope = backgroundScope) { File(application.filesDir, "actions.preferences_pb") }
        val certificates = VpnCertificateStore(application, store, VpnSecretBox { error("unused") }, FakeSettings())
        return VpnProfileActions(controller, profiles, certificates, UserVpnCommands(controller, UserVpnIntent(FakeEnvironment())))
    }
}
