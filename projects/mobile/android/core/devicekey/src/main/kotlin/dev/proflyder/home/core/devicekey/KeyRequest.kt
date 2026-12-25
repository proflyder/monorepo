package dev.proflyder.home.core.devicekey

enum class KeyAuthentication {
    NONE,
    BIOMETRIC,
    BIOMETRIC_OR_CREDENTIAL,
}

class KeyRequest(
    val alias: String,
    val attestationChallenge: ByteArray,
    val authentication: KeyAuthentication,
    val signsForTls: Boolean = false,
    val prefersStrongBox: Boolean = true,
)
