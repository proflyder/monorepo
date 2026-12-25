package agenthub.protocol

import agenthub.proto.common.v1.VersionRange

object HubContract {
    val CHANNEL_VERSIONS: VersionRange = VersionRange.newBuilder().setMin(2).setMax(2).build()

    const val CHANNEL_ALPN = "hub-channel/1"
    const val SERVER_NAME_SUFFIX = ".hub.internal"
    const val CHANNEL_EXPORTER_LABEL = "EXPERIMENTAL agent-hub channel v1"
    const val GRANT_PAYLOAD_TYPE = "application/vnd.agent-hub.grant-statement.v1+protobuf"
    const val INVITE_PREFIX = "agenthub1:"
    const val ENROLMENT_CODE_LABEL = "agent-hub enrolment code v2"
    const val KEY_COMMITMENT_LABEL = "agent-hub key commitment v1"
    const val ATTESTATION_CHALLENGE_LABEL = "agent-hub attestation challenge v1"

    const val MAX_FRAME_BYTES = 16 * 1024
    const val MAX_GRANT_SECONDS = 30 * 24 * 60 * 60
    const val DIGEST_BYTES = 32
    const val EXPORTER_BYTES = 32
    const val NONCE_BYTES = 32
    const val ENROLMENT_SECRET_BYTES = 16
    const val ENROLMENT_NONCE_BYTES = 32
    const val MAX_RELAY_ADDRESS_CHARS = 255
}

class ContractViolation(val reason: Reason) : Exception(reason.name) {
    enum class Reason {
        EMPTY,
        TOO_LARGE,
        TRUNCATED,
        TRAILING,
        MALFORMED,
        FIELD,
        ACTION,
        NOT_REQUESTED,
        INVITE,
        VERSION,
    }
}

internal fun ensure(condition: Boolean, reason: ContractViolation.Reason) {
    if (!condition) throw ContractViolation(reason)
}

internal inline fun <T> parsing(reason: ContractViolation.Reason, block: () -> T): T =
    runCatching(block).getOrElse { throw ContractViolation(reason) }
