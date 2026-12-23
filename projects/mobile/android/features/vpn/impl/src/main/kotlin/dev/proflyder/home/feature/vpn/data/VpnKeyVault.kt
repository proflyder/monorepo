package dev.proflyder.home.feature.vpn.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.stringPreferencesKey
import com.wireguard.crypto.Key
import com.wireguard.crypto.KeyPair
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration
import kotlin.time.Duration.Companion.nanoseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.flow.first

internal sealed interface StoredKey {
    data class Ready(val pair: KeyPair) : StoredKey

    data object Absent : StoredKey

    data object Unavailable : StoredKey
}

internal class SealedKey(val pair: KeyPair, private val sealed: String) {
    val publicKey: String = pair.publicKey.toBase64()

    fun writeTo(preferences: MutablePreferences) {
        preferences[VpnKeyVault.KEY_PRIVATE] = sealed
        preferences[VpnKeyVault.KEY_PUBLIC] = publicKey
    }
}

@SingleIn(AppScope::class)
@Inject
internal class VpnKeyVault(
    private val dataStore: DataStore<Preferences>,
    private val box: VpnSecretBox,
    private val clock: Clock,
) {
    @Volatile
    private var registeredNanos: Long? = null

    suspend fun stored(): StoredKey = suspendRunCatching { dataStore.data.first()[KEY_PRIVATE] }
        .fold(onSuccess = ::open, onFailure = { StoredKey.Unavailable })

    fun seal(pair: KeyPair): SealedKey? = runCatching { SealedKey(pair, box.seal(pair.privateKey.toBase64())) }.getOrNull()

    fun newKeyRegistered() {
        registeredNanos = clock.elapsedNanos()
    }

    fun peerSyncRemaining(): Duration {
        val since = registeredNanos ?: return Duration.ZERO
        return (PEER_SYNC - (clock.elapsedNanos() - since).nanoseconds).coerceAtLeast(Duration.ZERO)
    }

    private fun open(sealed: String?): StoredKey {
        if (sealed == null) return StoredKey.Absent
        val encoded = box.open(sealed) ?: return if (box.lost(sealed)) StoredKey.Absent else StoredKey.Unavailable
        return runCatching { KeyPair(Key.fromBase64(encoded)) }.fold(StoredKey::Ready) { StoredKey.Absent }
    }

    internal companion object {
        val KEY_PRIVATE = stringPreferencesKey("vpn_wireguard_private_key")
        val KEY_PUBLIC = stringPreferencesKey("vpn_wireguard_public_key")
        val PEER_SYNC = 35.seconds
    }
}
