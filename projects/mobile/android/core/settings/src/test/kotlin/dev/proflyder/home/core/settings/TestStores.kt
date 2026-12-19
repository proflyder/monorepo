package dev.proflyder.home.core.settings

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CoroutineScope

internal class PrefixCipher(private val prefix: String) : TokenCipher {
    override fun encrypt(plaintext: String): String = prefix + plaintext

    override fun decrypt(encoded: String): String? = encoded.takeIf { it.startsWith(prefix) }?.removePrefix(prefix)
}

internal class FixedGroup(
    override val cipher: TokenCipher,
    override val entries: List<SealedEntry>,
) : SealedPreferences

internal fun testDataStore(scope: CoroutineScope): DataStore<Preferences> {
    val file = File(System.getProperty("java.io.tmpdir"), "settings-${UUID.randomUUID()}.preferences_pb")
    file.deleteOnExit()
    return PreferenceDataStoreFactory.create(scope = scope, produceFile = { file })
}
