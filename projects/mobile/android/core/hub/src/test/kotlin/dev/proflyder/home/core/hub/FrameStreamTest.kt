package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.OpenApp
import agenthub.protocol.ContractViolation
import com.google.protobuf.MessageLite
import com.google.protobuf.Parser
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.File
import java.io.InputStream
import kotlin.random.Random
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class FrameStreamTest {
    private class Trickle(bytes: ByteArray, private val random: Random) : InputStream() {
        private val source = ByteArrayInputStream(bytes)

        override fun read(): Int = source.read()

        override fun read(target: ByteArray, offset: Int, length: Int): Int =
            source.read(target, offset, random.nextInt(1, length.coerceAtLeast(1) + 1).coerceAtMost(length))
    }

    private val fixtures = Json.parseToJsonElement(File(FIXTURES).readText()).jsonObject

    @Test
    fun sharedFramesAreReadAndWrittenByteForByte() {
        val frames = fixtures.getValue("frames").jsonArray.map { it.jsonObject }
        val parsers = mapOf("ClientFrame" to ClientFrame.parser(), "GuardFrame" to GuardFrame.parser())

        parsers.forEach { (message, parser) ->
            val shared = frames.filter { it.text("message") == message }.map { it.text("frame").hex() }
            assertTrue(message, shared.isNotEmpty())
            shared.forEach { assertArrayEquals(it, copied(it, parser)) }
        }
    }

    private fun copied(frame: ByteArray, parser: Parser<out MessageLite>): ByteArray {
        val output = ByteArrayOutputStream()
        FrameStream(ByteArrayInputStream(frame), output).run { write(read(parser)) }
        return output.toByteArray()
    }

    @Test
    fun sharedBadFramesAreRefused() {
        val rejected = fixtures.getValue("rejected_frames").jsonArray.map { it.jsonObject }
        rejected.filter { it.text("error") != "Trailing" }.forEach { case ->
            val error = failure(case.text("frame").hex())
            assertTrue(case.text("name"), error is ContractViolation || error is EOFException)
        }
    }

    @Test
    fun framesSurviveAnySplitOfTheStreamAndLeaveTheRestUnread() {
        val random = Random(SEED)
        repeat(2_000) { assertSurvivesSplitting(randomRequest(random), random) }
    }

    @Test
    fun randomBytesNeverFailInAnotherWay() {
        val random = Random(SEED)
        repeat(20_000) {
            val error = failure(randomFrame(random))
            assertTrue(error.toString(), error == null || error is ContractViolation || error is EOFException)
        }
    }

    private fun randomRequest(random: Random): ClientFrame = ClientFrame.newBuilder()
        .setRequestId(random.nextLong())
        .setOpenApp(OpenApp.newBuilder().setAppId("a".repeat(random.nextInt(1, 200))))
        .build()

    private fun randomFrame(random: Random): ByteArray =
        byteArrayOf(0, 0, 0, random.nextInt(0, 48).toByte()) + random.nextBytes(random.nextInt(0, 48))

    private fun assertSurvivesSplitting(message: ClientFrame, random: Random) {
        val rest = random.nextBytes(random.nextInt(0, 32))
        val wire = ByteArrayOutputStream().also { FrameStream(InputStream.nullInputStream(), it).write(message) }
        val input = Trickle(wire.toByteArray() + rest, random)

        assertEquals(message, FrameStream(input, wire).read(ClientFrame.parser()))
        assertArrayEquals(rest, input.readAllBytes())
    }

    private fun failure(bytes: ByteArray): Throwable? = runCatching {
        FrameStream(ByteArrayInputStream(bytes), ByteArrayOutputStream()).read(GuardFrame.parser())
    }.exceptionOrNull()

    private fun Map<String, kotlinx.serialization.json.JsonElement>.text(key: String) = getValue(key).jsonPrimitive.content

    private fun String.hex(): ByteArray = chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    private companion object {
        const val SEED = 20261225
        const val FIXTURES = "solutions/agent-hub/testdata/contract/hub-v1.json"
    }
}
