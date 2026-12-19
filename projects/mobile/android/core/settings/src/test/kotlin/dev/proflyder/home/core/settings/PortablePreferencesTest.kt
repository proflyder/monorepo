package dev.proflyder.home.core.settings

import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.mutablePreferencesOf
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PortablePreferencesTest {
    private val sealed = setOf("bearer_token_ciphertext", "vpn_wireguard_private_key")

    @Test
    fun settingsSurviveARoundTripWithoutSecretsOrDeviceState() {
        val source = mutablePreferencesOf(
            stringPreferencesKey("appearance_theme") to "emerald",
            booleanPreferencesKey("vpn_auto_connect") to true,
            longPreferencesKey("push_registered_at") to 5L,
            stringSetPreferencesKey("tags") to setOf("a", "b"),
            stringPreferencesKey("bearer_token_ciphertext") to "sealed",
            stringPreferencesKey("push_token") to "fcm",
        )

        val text = PortablePreferences.encode(source, sealed)
        val values = checkNotNull(PortablePreferences.decode(text, sealed))
        val target = mutablePreferencesOf()
        PortablePreferences.apply(target, values)

        assertEquals("emerald", target[stringPreferencesKey("appearance_theme")])
        assertEquals(true, target[booleanPreferencesKey("vpn_auto_connect")])
        assertEquals(setOf("a", "b"), target[stringSetPreferencesKey("tags")])
        assertNull(target[stringPreferencesKey("bearer_token_ciphertext")])
        assertNull(target[stringPreferencesKey("push_token")])
        assertNull(target[longPreferencesKey("push_registered_at")])
        assertFalse(text.contains("sealed"))
    }

    @Test
    fun aForeignFileIsRejected() {
        assertNull(PortablePreferences.decode(fixture("backup_foreign.json"), sealed))
        assertNull(PortablePreferences.decode("not json", sealed))
        assertNull(PortablePreferences.decode(fixture("backup_future.json"), sealed))
    }

    @Test
    fun anImportedFileCannotInjectSecrets() {
        val text = fixture("backup_injected_secret.json")

        assertEquals(emptyMap<String, PortableValue>(), PortablePreferences.decode(text, sealed))
    }

    private fun fixture(name: String): String = checkNotNull(javaClass.getResource("/fixtures/$name")).readText()
}
