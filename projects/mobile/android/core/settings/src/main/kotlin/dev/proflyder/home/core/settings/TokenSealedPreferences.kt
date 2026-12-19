package dev.proflyder.home.core.settings

import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding

@ContributesIntoSet(AppScope::class, binding = binding<SealedPreferences>())
@Inject
class TokenSealedPreferences(override val cipher: TokenCipher) : SealedPreferences {
    override val entries: List<SealedEntry> = listOf(SealedEntry(StoredTokenSource.KEY_TOKEN_CIPHERTEXT))
}
