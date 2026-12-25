package dev.proflyder.home.feature.secrets.presentation

import android.content.Context
import android.os.Build
import android.util.Base64
import androidx.annotation.RequiresApi
import androidx.core.content.edit
import dev.proflyder.home.core.devicekey.KeyAuthentication
import dev.proflyder.home.core.devicekey.KeyRequest
import dev.proflyder.home.core.devicekey.KeystoreKeys
import dev.proflyder.home.core.devicekey.SigningKey
import java.security.KeyPair
import java.util.UUID

internal class DeviceKeyStore(private val context: Context) {
    private val keys = KeystoreKeys()

    fun activeAlias(): String = preferences().getString(ACTIVE_ALIAS_KEY, ALIAS) ?: ALIAS

    fun activate(alias: String) {
        preferences().edit(commit = true) { putString(ACTIVE_ALIAS_KEY, alias) }
    }

    fun newStagingAlias(): String = STAGING_PREFIX + UUID.randomUUID()

    fun publicKey(alias: String): String? = keys.publicKey(alias)?.let(::encode)

    fun certificateChain(alias: String): List<String> = keys.certificates(alias).map { encode(it.encoded) }

    fun deleteAlias(alias: String) = keys.delete(alias)

    fun sweepStagingAliases(keep: String?) =
        keys.aliases(STAGING_PREFIX).filter { it != keep }.forEach(::deleteAlias)

    fun signingKey(): SigningKey = keys.signingKey(activeAlias())

    @RequiresApi(Build.VERSION_CODES.P)
    fun createPair(alias: String, attestationChallenge: String): KeyPair? = keys.create(
        KeyRequest(alias, attestationChallenge.toByteArray(Charsets.UTF_8), KeyAuthentication.BIOMETRIC_OR_CREDENTIAL),
    )

    private fun preferences() = context.deviceKeyPreferences()

    companion object {
        private const val ALIAS = "home_secrets_step_up"
        private const val STAGING_PREFIX = "home_secrets_step_up_staging_"
        private const val ACTIVE_ALIAS_KEY = "active_alias"

        fun encode(bytes: ByteArray): String =
            Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
    }
}
