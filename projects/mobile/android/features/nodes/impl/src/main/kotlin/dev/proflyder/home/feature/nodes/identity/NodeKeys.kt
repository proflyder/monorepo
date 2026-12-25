package dev.proflyder.home.feature.nodes.identity

import dev.proflyder.home.core.devicekey.SigningKey
import dev.proflyder.home.core.hub.ChannelIdentity

internal enum class PhoneSupport {
    READY,
    OLD_ANDROID,
    NO_BIOMETRIC,
}

internal enum class ApprovalKeyState {
    READY,
    INVALIDATED,
    MISSING,
}

internal class CreatedKey(
    val alias: String,
    val publicKeySpki: ByteArray,
    val certificates: List<ByteArray>,
)

internal interface NodeKeys {
    fun support(): PhoneSupport

    fun createChannelKey(attestationChallenge: ByteArray): CreatedKey?

    fun createApprovalKey(attestationChallenge: ByteArray): CreatedKey?

    fun channel(alias: String): ChannelIdentity?

    fun approvalState(alias: String): ApprovalKeyState

    fun approvalSignature(alias: String): SigningKey

    fun delete(alias: String)

    fun deleteAllExcept(aliases: Set<String>)
}
