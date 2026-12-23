package dev.proflyder.home.feature.vpn.environment

import android.net.ConnectivityManager
import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.vpn.HomeNetworkState
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AndroidNetworkEnvironmentTest {
    private object NoServer : ConnectionSettingsStore {
        override val config = MutableStateFlow(ConnectionConfig())
        override val tokenStatus = MutableStateFlow(TokenStatus.ABSENT)

        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    @Test
    fun aStartWithoutAnyNetworkIsOffline() = runTest(UnconfinedTestDispatcher()) {
        val application = RuntimeEnvironment.getApplication()
        shadowOf(application.getSystemService(ConnectivityManager::class.java)).clearAllNetworks()
        val environment = AndroidNetworkEnvironment(
            application,
            NoServer,
            FakeAppLogger(),
            backgroundScope,
            UnconfinedTestDispatcher(testScheduler),
        )

        assertEquals(HomeNetworkState.Offline, environment.state.first { it != HomeNetworkState.Unknown })
    }
}
