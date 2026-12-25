package agenthub.protocol

import java.math.BigInteger

class EnrolmentKeys(
    private val nodeSpki: ByteArray,
    private val channelSpki: ByteArray,
    approvalSpki: ByteArray?,
) {
    private val approvalSpki = approvalSpki ?: ByteArray(0)

    fun commitment(): ByteArray =
        labelledDigest(HubContract.KEY_COMMITMENT_LABEL, nodeSpki, channelSpki, approvalSpki)

    fun confirmationCode(nonce: ByteArray): String {
        ensure(nonce.size == HubContract.ENROLMENT_NONCE_BYTES, ContractViolation.Reason.FIELD)
        val digest = labelledDigest(
            HubContract.ENROLMENT_CODE_LABEL,
            commitment(),
            nonce,
            nodeSpki,
            channelSpki,
            approvalSpki,
        )
        return BigInteger(1, digest.copyOf(CODE_BYTES))
            .mod(CODE_MODULUS)
            .toString()
            .padStart(CODE_DIGITS, '0')
    }

    private companion object {
        const val CODE_BYTES = 8
        const val CODE_DIGITS = 8
        val CODE_MODULUS: BigInteger = BigInteger.TEN.pow(CODE_DIGITS)
    }
}
