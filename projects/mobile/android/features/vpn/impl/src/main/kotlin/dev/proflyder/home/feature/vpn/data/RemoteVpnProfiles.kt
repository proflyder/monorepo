package dev.proflyder.home.feature.vpn.data

import dev.proflyder.home.core.model.DeviceIdentity
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import com.wireguard.crypto.KeyPair
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.VpnProfile
import dev.proflyder.home.core.network.VpnProfileApi
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.feature.vpn.VpnProfileProblem
import dev.proflyder.home.feature.vpn.VpnProfileState
import dev.proflyder.home.feature.vpn.VpnProfiles
import dev.proflyder.home.feature.vpn.knownProfile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

@SingleIn(AppScope::class)
@Inject
internal class RemoteVpnProfiles(
    private val dataStore: DataStore<Preferences>,
    private val api: VpnProfileApi,
    private val keys: VpnKeyVault,
    private val identity: DeviceIdentity,
    private val connection: ConnectionSettingsStore,
    scope: CoroutineScope,
) : VpnProfiles {
    private val mutableState = MutableStateFlow<VpnProfileState>(VpnProfileState.Loading)
    private val lock = Mutex()
    private val restored = scope.async { restore() }

    override val state: StateFlow<VpnProfileState> = mutableState.asStateFlow()

    private suspend fun restore() {
        val saved = suspendRunCatching { dataStore.data.first() }.getOrNull()
        val stored = StoredVpnProfile.decode(saved?.get(KEY_PROFILE))?.takeIf { registered(saved?.get(VpnKeyVault.KEY_PUBLIC)) }
        mutableState.value = stored?.let(VpnProfileState::Ready) ?: VpnProfileState.Missing
    }

    private suspend fun registered(publicKey: String?): Boolean = when (val key = keys.stored()) {
        is StoredKey.Ready -> publicKey == null || publicKey == key.pair.publicKey.toBase64()
        StoredKey.Absent -> false
        StoredKey.Unavailable -> true
    }

    override suspend fun ensure(): VpnProfile? = locked {
        current() ?: request(rotate = false) ?: mutableState.value.knownProfile
    }

    override suspend fun refresh(): Boolean = locked {
        val outcome = attempt(rotate = false)
        if (outcome is Registration.Done) mutableState.value = VpnProfileState.Ready(outcome.profile)
        outcome is Registration.Done
    }

    override suspend fun reissue(): Boolean = locked { request(rotate = true) != null }

    private suspend fun <T> locked(block: suspend () -> T): T {
        restored.await()
        return lock.withLock { block() }
    }

    override suspend fun forget(): Boolean = locked {
        when (val removed = api.remove(identity.deviceId())) {
            is Outcome.Success -> clearLocal()
            is Outcome.Failure -> fail(VpnProblems.of(removed.failure))
        }
        mutableState.value == VpnProfileState.Missing
    }

    private fun current(): VpnProfile? = when (val value = mutableState.value) {
        is VpnProfileState.Ready -> value.profile
        else -> null
    }

    private suspend fun request(rotate: Boolean): VpnProfile? {
        val previous = mutableState.value.knownProfile
        mutableState.value = VpnProfileState.Loading
        return when (val outcome = attempt(rotate)) {
            is Registration.Done -> outcome.profile.also { mutableState.value = VpnProfileState.Ready(it) }
            is Registration.Failed -> fail(outcome.problem, previous)
        }
    }

    private suspend fun attempt(rotate: Boolean): Registration {
        val config = connection.config.value
        if (!config.isConfigured || !config.hasToken) return Registration.Failed(VpnProfileProblem.NOT_CONFIGURED)
        return register(if (rotate) StoredKey.Absent else keys.stored())
    }

    private suspend fun register(stored: StoredKey): Registration {
        val pair = when (stored) {
            is StoredKey.Ready -> stored.pair
            StoredKey.Absent -> KeyPair()
            StoredKey.Unavailable -> return Registration.Failed(VpnProfileProblem.KEY)
        }
        val key = keys.seal(pair) ?: return Registration.Failed(VpnProfileProblem.KEY)
        return when (val outcome = api.register(identity.deviceId(), key.publicKey, identity.defaultName())) {
            is Outcome.Success -> save(outcome.value, key, fresh = stored == StoredKey.Absent)
            is Outcome.Failure -> Registration.Failed(VpnProblems.of(outcome.failure))
        }
    }

    private suspend fun save(profile: VpnProfile, key: SealedKey, fresh: Boolean): Registration {
        val saved = suspendRunCatching { dataStore.edit { it.write(profile, key) } }
        if (saved.isFailure && fresh) return Registration.Failed(VpnProfileProblem.KEY)
        if (fresh) keys.newKeyRegistered()
        return Registration.Done(profile)
    }

    private fun MutablePreferences.write(profile: VpnProfile, key: SealedKey) {
        key.writeTo(this)
        this[KEY_PROFILE] = StoredVpnProfile.encode(profile)
    }

    private fun fail(problem: VpnProfileProblem, profile: VpnProfile? = mutableState.value.knownProfile): VpnProfile? {
        mutableState.value = VpnProfileState.Failed(problem, profile)
        return null
    }

    private suspend fun clearLocal() {
        suspendRunCatching { dataStore.edit { it.forgetProfile() } }
        mutableState.value = VpnProfileState.Missing
    }

    private fun MutablePreferences.forgetProfile() {
        listOf(KEY_PROFILE, VpnKeyVault.KEY_PRIVATE, VpnKeyVault.KEY_PUBLIC).forEach { remove(it) }
    }

    private sealed interface Registration {
        class Done(val profile: VpnProfile) : Registration

        class Failed(val problem: VpnProfileProblem) : Registration
    }

    internal companion object {
        val KEY_PROFILE = stringPreferencesKey("vpn_profile")
    }
}
