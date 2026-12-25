package agenthub.protocol

import java.nio.ByteBuffer

internal fun labelledDigest(label: String, vararg parts: ByteArray): ByteArray {
    val framed = listOf(label.toByteArray(), *parts).flatMap { listOf(length(it), it) }
    return sha256(*framed.toTypedArray())
}

private fun length(part: ByteArray): ByteArray =
    ByteBuffer.allocate(Int.SIZE_BYTES).putInt(part.size).array()
