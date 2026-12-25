package agenthub.protocol

import java.math.BigInteger
import java.security.MessageDigest

object KeyIds {
    private const val ID_BYTES = 20
    private const val ID_CHARS = 32
    private const val BASE = 32
    private const val DIGITS = "0123456789abcdefghijklmnopqrstuv"
    private const val SYMBOLS = "abcdefghijklmnopqrstuvwxyz234567"
    private val APP_ID = Regex("[a-z0-9]([a-z0-9-]{0,30}[a-z0-9])?")

    fun digest(publicKeySpki: ByteArray): ByteArray = sha256(publicKeySpki)

    fun fromDigest(keySha256: ByteArray): String {
        ensure(keySha256.size == HubContract.DIGEST_BYTES, ContractViolation.Reason.FIELD)
        return BigInteger(1, keySha256.copyOf(ID_BYTES))
            .toString(BASE)
            .padStart(ID_CHARS, '0')
            .map { SYMBOLS[DIGITS.indexOf(it)] }
            .joinToString("")
    }

    fun isId(text: String): Boolean = text.length == ID_CHARS && text.all { it in SYMBOLS }

    fun isAppId(text: String): Boolean = APP_ID.matches(text)

    fun serverName(nodeId: String): String = nodeId + HubContract.SERVER_NAME_SUFFIX
}

internal fun sha256(vararg parts: ByteArray): ByteArray {
    val digest = MessageDigest.getInstance("SHA-256")
    parts.forEach(digest::update)
    return digest.digest()
}
