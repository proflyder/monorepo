package dev.proflyder.home.core.settings

import androidx.datastore.preferences.core.Preferences

data class SealedEntry(
    val key: Preferences.Key<String>,
    val companions: Set<Preferences.Key<*>> = emptySet(),
)

interface SealedPreferences {
    val cipher: TokenCipher
    val entries: List<SealedEntry>
}
