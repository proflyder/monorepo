package agenthub.protocol

object Dsse {
    fun preAuthenticationEncoding(payloadType: String, payload: ByteArray): ByteArray {
        val type = payloadType.toByteArray()
        return "DSSEv1 ${type.size} $payloadType ${payload.size} ".toByteArray() + payload
    }
}
