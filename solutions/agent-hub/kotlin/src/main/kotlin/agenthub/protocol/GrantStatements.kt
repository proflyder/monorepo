package agenthub.protocol

import agenthub.proto.channel.v1.ChallengeRequest
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.Role

object GrantStatements {
    private val KNOWN_ROLES = setOf(Role.ROLE_OWNER, Role.ROLE_VIEWER, Role.ROLE_ASSISTANT)

    fun decode(payload: ByteArray): GrantStatement {
        val statement = parsing(ContractViolation.Reason.MALFORMED) {
            GrantStatement.parseFrom(payload)
        }
        ensure(knownFields(statement).contentEquals(payload), ContractViolation.Reason.MALFORMED)
        ensure(hasValidFields(statement), ContractViolation.Reason.FIELD)
        ensure(fitsAction(statement), ContractViolation.Reason.ACTION)
        return statement
    }

    fun requireAnswer(
        statement: GrantStatement,
        request: ChallengeRequest,
        nodeId: String,
        clientId: String,
        tlsExporter: ByteArray,
    ) {
        val same = statement.nodeId == nodeId &&
            statement.clientId == clientId &&
            statement.tlsExporter.toByteArray().contentEquals(tlsExporter) &&
            statement.action == request.action &&
            statement.targetClientId == request.targetClientId &&
            statement.appId == request.appId &&
            statement.durationS == request.durationS &&
            statement.untilRevoked == request.untilRevoked
        ensure(same, ContractViolation.Reason.NOT_REQUESTED)
    }

    fun signedBytes(payload: ByteArray): ByteArray =
        Dsse.preAuthenticationEncoding(HubContract.GRANT_PAYLOAD_TYPE, payload)

    private fun knownFields(statement: GrantStatement): ByteArray =
        GrantStatement.newBuilder()
            .setNodeId(statement.nodeId)
            .setClientId(statement.clientId)
            .setTargetClientId(statement.targetClientId)
            .setChannelKeySha256(statement.channelKeySha256)
            .setAppId(statement.appId)
            .setRoleValue(statement.roleValue)
            .setActionValue(statement.actionValue)
            .setDurationS(statement.durationS)
            .setNonce(statement.nonce)
            .setTlsExporter(statement.tlsExporter)
            .setPolicyRevision(statement.policyRevision)
            .setUntilRevoked(statement.untilRevoked)
            .build()
            .toByteArray()

    private fun hasValidFields(statement: GrantStatement): Boolean =
        KeyIds.isId(statement.nodeId) &&
            KeyIds.isId(statement.clientId) &&
            statement.channelKeySha256.size() == HubContract.DIGEST_BYTES &&
            statement.targetClientId ==
            KeyIds.fromDigest(statement.channelKeySha256.toByteArray()) &&
            (statement.appId.isEmpty() || KeyIds.isAppId(statement.appId)) &&
            statement.nonce.size() == HubContract.NONCE_BYTES &&
            statement.tlsExporter.size() == HubContract.EXPORTER_BYTES &&
            statement.role in KNOWN_ROLES

    private fun fitsAction(statement: GrantStatement): Boolean {
        val hasApp = statement.appId.isNotEmpty()
        val isTimed = !statement.untilRevoked && statement.durationS in 1..HubContract.MAX_GRANT_SECONDS
        val hasNoTerm = !statement.untilRevoked && statement.durationS == 0
        return when (statement.action) {
            GrantAction.GRANT_ACTION_OPEN -> hasApp && (isTimed || isLasting(statement))
            GrantAction.GRANT_ACTION_RENEW -> hasApp && isTimed
            GrantAction.GRANT_ACTION_CLOSE -> hasApp && hasNoTerm
            GrantAction.GRANT_ACTION_REVOKE_CLIENT -> !hasApp && hasNoTerm
            else -> false
        }
    }

    private fun isLasting(statement: GrantStatement): Boolean =
        statement.untilRevoked && statement.durationS == 0 && statement.role == Role.ROLE_ASSISTANT
}
