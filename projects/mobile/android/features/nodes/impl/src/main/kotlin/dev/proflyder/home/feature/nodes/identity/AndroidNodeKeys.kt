package dev.proflyder.home.feature.nodes.identity

import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.os.Build
import androidx.annotation.RequiresApi
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.KeyAuthentication
import dev.proflyder.home.core.devicekey.KeyRequest
import dev.proflyder.home.core.devicekey.KeystoreKeys
import dev.proflyder.home.core.devicekey.SigningKey
import dev.proflyder.home.core.hub.ChannelIdentity
import dev.zacsweers.metro.Inject
import java.util.UUID

@Inject
internal class AndroidNodeKeys(private val context: Context) : NodeKeys {
    private val keys = KeystoreKeys()

    override fun support(): PhoneSupport = when {
        Build.VERSION.SDK_INT < Build.VERSION_CODES.S -> PhoneSupport.OLD_ANDROID
        !hasStrongBiometric() -> PhoneSupport.NO_BIOMETRIC
        else -> PhoneSupport.READY
    }

    override fun createChannelKey(attestationChallenge: ByteArray): CreatedKey? = create(
        KeyRequest(
            alias = newAlias(CHANNEL),
            attestationChallenge = attestationChallenge,
            authentication = KeyAuthentication.NONE,
            signsForTls = true,
            prefersStrongBox = false,
        ),
    )

    override fun createApprovalKey(attestationChallenge: ByteArray): CreatedKey? = create(
        KeyRequest(
            alias = newAlias(APPROVAL),
            attestationChallenge = attestationChallenge,
            authentication = KeyAuthentication.BIOMETRIC,
        ),
    )

    override fun channel(alias: String): ChannelIdentity? {
        val key = keys.privateKey(alias) ?: return null
        val certificate = keys.certificates(alias).firstOrNull() ?: return null
        return ChannelIdentity(certificate, key)
    }

    override fun approvalState(alias: String): ApprovalKeyState = when (val key = keys.signingKey(alias)) {
        is SigningKey.Ready -> ApprovalKeyState.READY
        is SigningKey.Failed -> stateOf(key.reason)
    }

    override fun approvalSignature(alias: String): SigningKey = keys.signingKey(alias)

    override fun delete(alias: String) = keys.delete(alias)

    override fun deleteAllExcept(aliases: Set<String>) =
        keys.aliases(PREFIX).filter { it !in aliases }.forEach(keys::delete)

    private fun stateOf(failure: DeviceSignatureFailure): ApprovalKeyState = when (failure) {
        DeviceSignatureFailure.KEY_INVALIDATED -> ApprovalKeyState.INVALIDATED
        DeviceSignatureFailure.KEY_MISSING -> ApprovalKeyState.MISSING
        else -> ApprovalKeyState.READY
    }

    private fun create(request: KeyRequest): CreatedKey? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        val pair = keys.create(request) ?: return null
        return CreatedKey(request.alias, pair.public.encoded, keys.certificates(request.alias).map { it.encoded })
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun hasStrongBiometric(): Boolean {
        val manager = context.getSystemService(BiometricManager::class.java) ?: return false
        val answer = manager.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        return answer == BiometricManager.BIOMETRIC_SUCCESS
    }

    private fun newAlias(kind: String): String = "$PREFIX$kind.${UUID.randomUUID()}"

    private companion object {
        const val PREFIX = "nodes."
        const val CHANNEL = "channel"
        const val APPROVAL = "approval"
    }
}
