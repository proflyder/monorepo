package dev.proflyder.home.feature.vpn.data

import dev.proflyder.home.core.settings.KeystoreTokenCipher
import dev.proflyder.home.core.settings.TokenCipher
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn

@SingleIn(AppScope::class)
internal class VpnSecretBox(create: () -> TokenCipher) {
    @Inject
    constructor() : this({ KeystoreTokenCipher(ALIAS) })

    val cipher: TokenCipher by lazy(create)

    fun seal(plaintext: String): String = cipher.encrypt(plaintext)

    fun open(sealed: String?): String? = sealed?.let(cipher::decrypt)

    fun lost(sealed: String): Boolean = cipher.isUndecryptable(sealed)

    private companion object {
        const val ALIAS = "dev.proflyder.home.vpn.secrets.v1"
    }
}
