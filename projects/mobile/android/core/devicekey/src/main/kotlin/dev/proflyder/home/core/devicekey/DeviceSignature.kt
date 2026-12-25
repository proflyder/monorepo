package dev.proflyder.home.core.devicekey

import java.security.Signature

enum class DeviceSignatureFailure {
    UNSUPPORTED,
    KEY_MISSING,
    KEYSTORE,
    AUTHENTICATION,
    KEY_INVALIDATED,
}

sealed interface DeviceSignatureResult {
    class Signed(val signature: ByteArray) : DeviceSignatureResult

    data object Cancelled : DeviceSignatureResult

    data class Failed(val reason: DeviceSignatureFailure) : DeviceSignatureResult
}

sealed interface SigningKey {
    data class Ready(val signature: Signature) : SigningKey

    data class Failed(val reason: DeviceSignatureFailure) : SigningKey
}
