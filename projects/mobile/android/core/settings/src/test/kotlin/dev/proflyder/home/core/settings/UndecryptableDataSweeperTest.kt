package dev.proflyder.home.core.settings

import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UndecryptableDataSweeperTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val store = testDataStore(scope)
    private val cipher = PrefixCipher("this-device:")
    private val token = stringPreferencesKey("bearer_token_ciphertext")
    private val p12 = stringPreferencesKey("vpn_ocserv_p12")
    private val certificate = stringPreferencesKey("vpn_certificate_name")
    private val theme = stringPreferencesKey("appearance_theme")
    private val groups: Set<SealedPreferences> = setOf(
        FixedGroup(cipher, listOf(SealedEntry(token), SealedEntry(p12, setOf(certificate)))),
    )
    private val sweeper = UndecryptableDataSweeper(store, groups, scope, Dispatchers.IO)

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun restoredCiphertextFromAnotherKeyIsClearedWithItsCompanions() = runBlocking {
        seed(token to "old-device:secret", p12 to "old-device:p12", certificate to "phone", theme to "emerald")

        val removed = sweeper.sweep()

        val left = store.data.first()
        assertEquals(setOf(token.name, p12.name), removed)
        assertNull(left[token])
        assertNull(left[p12])
        assertNull(left[certificate])
        assertEquals("emerald", left[theme])
    }

    @Test
    fun readableCiphertextStays() = runBlocking {
        seed(token to cipher.encrypt("secret"), p12 to "old-device:p12", certificate to "phone")

        val removed = sweeper.sweep()

        val left = store.data.first()
        assertEquals(setOf(p12.name), removed)
        assertEquals(cipher.encrypt("secret"), left[token])
    }

    @Test
    fun aFreshInstallHasNothingToSweep() = runBlocking {
        assertEquals(emptySet<String>(), sweeper.sweep())
    }

    private suspend fun seed(vararg values: Preferences.Pair<*>) {
        store.edit { it.putAll(*values) }
    }
}
