package dev.proflyder.home.feature.vpn.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.DeviceIdentity
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.VpnProfile
import dev.proflyder.home.core.network.VpnProfileApi
import dev.proflyder.home.core.settings.TokenCipher
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.feature.vpn.VpnProfileProblem
import dev.proflyder.home.feature.vpn.VpnProfileState
import dev.proflyder.home.feature.vpn.VpnSamples
import java.io.File
import kotlin.time.Duration
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RemoteVpnProfilesTest {
    @get:Rule
    val folder = TemporaryFolder()

    private class FakeApi : VpnProfileApi {
        val keys = mutableListOf<String>()
        var failure: RemoteFailure? = null
        var profile = VpnSamples.profile

        override suspend fun register(deviceId: String, publicKey: String, deviceName: String): Outcome<VpnProfile> {
            keys += publicKey
            return failure?.let { Outcome.Failure(it) } ?: Outcome.Success(profile)
        }

        override suspend fun remove(deviceId: String): Outcome<Boolean> = Outcome.Success(true)
    }

    private class FakeCipher : TokenCipher {
        var readable = true
        var lost = false

        override fun encrypt(plaintext: String): String = "sealed:$plaintext"

        override fun decrypt(encoded: String): String? = encoded.removePrefix("sealed:").takeIf { readable }

        override fun isUndecryptable(encoded: String): Boolean = lost
    }

    private object Phone : DeviceIdentity {
        override suspend fun deviceId(): String = "device-1"

        override fun defaultName(): String = "Pixel"
    }

    private object Configured : ConnectionSettingsStore {
        private val endpoint = (ServerEndpoint.parse("https://home.example.test") as EndpointParseResult.Valid).endpoint
        override val config = MutableStateFlow(ConnectionConfig(endpoint = endpoint, bearerToken = "tok-1"))
        override val tokenStatus = MutableStateFlow(TokenStatus.AVAILABLE)

        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private val api = FakeApi()
    private val cipher = FakeCipher()
    private val clock = FakeClock()

    private fun TestScope.store(): DataStore<Preferences> =
        PreferenceDataStoreFactory.create(scope = backgroundScope) { File(folder.root, "vpn.preferences_pb") }

    private fun vault(store: DataStore<Preferences>) = VpnKeyVault(store, VpnSecretBox { cipher }, clock)

    private fun TestScope.profiles(store: DataStore<Preferences>, vault: VpnKeyVault = vault(store)) =
        RemoteVpnProfiles(store, api, vault, Phone, Configured, backgroundScope)

    private suspend fun VpnKeyVault.publicKey(): String =
        (stored() as StoredKey.Ready).pair.publicKey.toBase64()

    @Test
    fun aFailedReissueKeepsTheRegisteredKeyAcrossARestart() = runTest {
        val store = store()
        val vault = vault(store)
        val profiles = profiles(store, vault)
        profiles.ensure()
        api.failure = RemoteFailure.Offline("down")

        assertFalse(profiles.reissue())
        assertNotEquals(api.keys[0], api.keys[1])
        assertEquals(api.keys[0], vault.publicKey())

        assertEquals(VpnSamples.profile, profiles(store).ensure())
        assertEquals(2, api.keys.size)
    }

    @Test
    fun aSuccessfulReissueStoresTheNewKeyWithTheProfile() = runTest {
        val store = store()
        val vault = vault(store)
        val profiles = profiles(store, vault)
        profiles.ensure()

        assertTrue(profiles.reissue())
        assertEquals(api.keys[1], vault.publicKey())
    }

    @Test
    fun aKeyThatCannotBeReadNowIsNotReplaced() = runTest {
        val store = store()
        profiles(store).ensure()
        cipher.readable = false

        val restarted = profiles(store)
        assertEquals(VpnSamples.profile, restarted.ensure())
        assertFalse(restarted.refresh())
        assertEquals(1, api.keys.size)

        cipher.readable = true
        assertEquals(api.keys[0], vault(store).publicKey())
    }

    @Test
    fun aLostKeyIsReplacedAndRegistered() = runTest {
        val store = store()
        profiles(store).ensure()
        cipher.readable = false
        cipher.lost = true

        profiles(store).ensure()
        assertEquals(2, api.keys.toSet().size)
    }

    @Test
    fun aProfileSavedForAnotherKeyIsRegisteredAgain() = runTest {
        val store = store()
        profiles(store).ensure()
        store.updateData { saved -> saved.toMutablePreferences().also { it[VpnKeyVault.KEY_PUBLIC] = "other" } }

        profiles(store).ensure()
        assertEquals(listOf(api.keys[0], api.keys[0]), api.keys)
    }

    @Test
    fun aRefreshTakesServerChangesWithTheSameKeyAndKeepsTheProfileOnFailure() = runTest {
        val profiles = profiles(store())
        profiles.ensure()
        val changed = VpnSamples.profile.copy(updatedUnix = 1_900_000_000)
        api.profile = changed

        assertTrue(profiles.refresh())
        assertEquals(1, api.keys.toSet().size)
        assertEquals(VpnProfileState.Ready(changed), profiles.state.value)

        api.failure = RemoteFailure.Timeout
        assertFalse(profiles.refresh())
        assertEquals(VpnProfileState.Ready(changed), profiles.state.value)
    }

    @Test
    fun aFirstRegistrationThatFailsIsReported() = runTest {
        api.failure = RemoteFailure.Timeout
        val profiles = profiles(store())
        profiles.ensure()
        assertEquals(VpnProfileState.Failed(VpnProfileProblem.OFFLINE), profiles.state.value)
    }

    @Test
    fun aNewKeyGetsTimeToReachTheVpnServer() = runTest {
        val store = store()
        val vault = vault(store)
        val profiles = profiles(store, vault)
        profiles.ensure()
        assertEquals(VpnKeyVault.PEER_SYNC, vault.peerSyncRemaining())

        clock.advanceMillis(VpnKeyVault.PEER_SYNC.inWholeMilliseconds + 1)
        assertEquals(Duration.ZERO, vault.peerSyncRemaining())

        profiles.refresh()
        assertEquals(Duration.ZERO, vault.peerSyncRemaining())
    }
}
