package agenthub.protocol

import com.google.protobuf.MessageLite
import com.google.protobuf.Parser
import java.nio.ByteBuffer

object HubFrames {
    class Frame(val body: ByteArray, val consumed: Int)

    fun encode(message: MessageLite): ByteArray {
        val body = message.toByteArray()
        ensure(body.isNotEmpty(), ContractViolation.Reason.EMPTY)
        ensure(body.size <= HubContract.MAX_FRAME_BYTES, ContractViolation.Reason.TOO_LARGE)
        return ByteBuffer.allocate(Int.SIZE_BYTES + body.size).putInt(body.size).put(body).array()
    }

    fun split(input: ByteArray): Frame? {
        if (input.size < Int.SIZE_BYTES) return null
        val length = ByteBuffer.wrap(input).int
        ensure(length != 0, ContractViolation.Reason.EMPTY)
        ensure(length in 1..HubContract.MAX_FRAME_BYTES, ContractViolation.Reason.TOO_LARGE)
        val consumed = Int.SIZE_BYTES + length
        if (input.size < consumed) return null
        return Frame(input.copyOfRange(Int.SIZE_BYTES, consumed), consumed)
    }

    fun <T : MessageLite> decode(parser: Parser<T>, input: ByteArray): T {
        val frame = split(input) ?: throw ContractViolation(ContractViolation.Reason.TRUNCATED)
        ensure(frame.consumed == input.size, ContractViolation.Reason.TRAILING)
        return decodeBody(parser, frame.body)
    }

    fun <T : MessageLite> decodeBody(parser: Parser<T>, body: ByteArray): T =
        parsing(ContractViolation.Reason.MALFORMED) { parser.parseFrom(body) }
}
