package dev.proflyder.home.core.hub

import agenthub.protocol.HubFrames
import com.google.protobuf.MessageLite
import com.google.protobuf.Parser
import java.io.DataInputStream
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer

internal class FrameStream(input: InputStream, private val output: OutputStream) {
    private val input = DataInputStream(input)

    fun write(message: MessageLite) {
        output.write(HubFrames.encode(message))
        output.flush()
    }

    fun <T : MessageLite> read(parser: Parser<T>): T {
        val prefix = exactly(Int.SIZE_BYTES)
        HubFrames.split(prefix)
        return HubFrames.decodeBody(parser, exactly(ByteBuffer.wrap(prefix).int))
    }

    private fun exactly(count: Int): ByteArray = ByteArray(count).also(input::readFully)
}
