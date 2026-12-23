package dev.proflyder.home.feature.vpn.data

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.feature.vpn.FakeActivation
import dev.proflyder.home.feature.vpn.FakeController
import dev.proflyder.home.feature.vpn.FakeEnvironment
import dev.proflyder.home.feature.vpn.FakeForeground
import dev.proflyder.home.feature.vpn.FakeProfiles
import dev.proflyder.home.feature.vpn.HomeNetworkState
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class VpnProfileSyncTest {
    private object Configured : ConnectionSettingsStore {
        private val endpoint = (ServerEndpoint.parse("https://home.example.test") as EndpointParseResult.Valid).endpoint
        override val config = MutableStateFlow(ConnectionConfig(endpoint = endpoint, bearerToken = "tok-1"))
        override val tokenStatus = MutableStateFlow(TokenStatus.AVAILABLE)

        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    @Test
    fun aSavedProfileIsRefreshedOnceAnHourWhenTheServerIsInReach() = runTest {
        val profiles = FakeProfiles()
        val environment = FakeEnvironment(HomeNetworkState.Away(setOf(1L)))
        val foreground = FakeForeground(true)
        val clock = FakeClock()
        VpnProfileSync(
            Configured, profiles, environment, FakeController(), FakeActivation(), foreground, clock, backgroundScope,
        ).start()
        runCurrent()
        assertEquals(0, profiles.refreshes)

        environment.state.value = HomeNetworkState.Home(setOf(2L))
        runCurrent()
        assertEquals(1, profiles.refreshes)

        foreground.move(false)
        runCurrent()
        foreground.move(true)
        runCurrent()
        assertEquals(1, profiles.refreshes)

        clock.advanceMillis(3_600_000)
        foreground.move(false)
        runCurrent()
        foreground.move(true)
        runCurrent()
        assertEquals(2, profiles.refreshes)
    }
}
