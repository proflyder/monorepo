package agenthub.protocol

import agenthub.proto.channel.v1.EnrolmentInvite
import java.util.Base64

object Enrolment {
    private val PRINTABLE = '!'..'~'

    fun parseInvite(text: String): EnrolmentInvite {
        ensure(text.startsWith(HubContract.INVITE_PREFIX), ContractViolation.Reason.INVITE)
        val encoded = text.removePrefix(HubContract.INVITE_PREFIX)
        return parsing(ContractViolation.Reason.INVITE) {
            val bytes = Base64.getUrlDecoder().decode(encoded)
            EnrolmentInvite.parseFrom(bytes).also { requireValid(it, bytes, encoded) }
        }
    }

    fun attestationChallenge(secret: ByteArray): ByteArray =
        labelledDigest(HubContract.ATTESTATION_CHALLENGE_LABEL, secret)

    private fun requireValid(invite: EnrolmentInvite, bytes: ByteArray, encoded: String) {
        val canonical = EnrolmentInvite.newBuilder()
            .setNodeKeySha256(invite.nodeKeySha256)
            .setRelayAddress(invite.relayAddress)
            .setSecret(invite.secret)
            .build()
            .toByteArray()
        val address = invite.relayAddress
        val valid = canonical.contentEquals(bytes) &&
            Base64.getUrlEncoder().withoutPadding().encodeToString(bytes) == encoded &&
            invite.nodeKeySha256.size() == HubContract.DIGEST_BYTES &&
            invite.secret.size() == HubContract.ENROLMENT_SECRET_BYTES &&
            address.length in 1..HubContract.MAX_RELAY_ADDRESS_CHARS &&
            address.all { it in PRINTABLE }
        ensure(valid, ContractViolation.Reason.INVITE)
    }
}
