package dev.proflyder.home.feature.secrets.presentation

import androidx.fragment.app.FragmentActivity
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult

internal data class DeviceKeyMaterial(
    val publicKey: String,
    val attestationChain: List<String>,
)

internal sealed interface DeviceKeyResult {
    data class Ready(val material: DeviceKeyMaterial) : DeviceKeyResult

    data class Failed(val reason: DeviceSignatureFailure) : DeviceKeyResult
}

internal interface SecretsDeviceSigner {
    fun isSupported(): Boolean

    fun createEnrollmentKey(attestationChallenge: String): DeviceKeyResult

    fun requestSignature(
        activity: FragmentActivity,
        payload: String,
        onResult: (DeviceSignatureResult) -> Unit,
    )

    fun promoteEnrollmentKey()

    fun discardEnrollmentKey()

    fun reconcileEnrollmentKey(serverPublicKey: String?)

    fun cancel()
}
