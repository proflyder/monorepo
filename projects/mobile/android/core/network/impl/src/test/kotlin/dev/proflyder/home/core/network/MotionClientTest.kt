package dev.proflyder.home.core.network

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket
import dev.proflyder.home.core.model.Outcome
import java.io.IOException
import java.net.ServerSocket
import java.net.Socket
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okio.Buffer
import okio.ByteString.Companion.decodeHex
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class MotionClientTest {
    private lateinit var server: MockWebServer

    @Before
    fun setUp() {
        server = MockWebServer().apply { start() }
    }

    @After
    fun tearDown() = server.shutdown()

    private class Store(config: ConnectionConfig) : ConnectionSettingsStore {
        override val config: StateFlow<ConnectionConfig> = MutableStateFlow(config)
        override val tokenStatus: StateFlow<TokenStatus> = MutableStateFlow(TokenStatus.AVAILABLE)
        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private fun endpoint(): ServerEndpoint =
        (ServerEndpoint.parse(server.url("/").toString().removeSuffix("/")) as EndpointParseResult.Valid).endpoint

    private fun client() = HttpMotionClient(
        testHttp(Store(ConnectionConfig(endpoint = endpoint(), controlEndpoint = endpoint(), bearerToken = "tok-1"))),
    )

    private fun fixture(): Buffer = Buffer().write(
        checkNotNull(javaClass.getResource("/fixtures/player/motion.hex")).readText().trim().decodeHex(),
    )

    @Test
    fun theStationStreamDecodesIntoPackets() = runBlocking {
        server.enqueue(MockResponse().setHeader("Content-Type", MotionWire.CONTENT_TYPE).setBody(fixture()))
        val packets = client().packets().toList()
        val request = server.takeRequest()
        assertEquals("/v1/player/motion", request.path)
        assertEquals(MotionWire.CONTENT_TYPE, request.getHeader("Accept"))
        assertEquals("Bearer tok-1", request.getHeader("Authorization"))
        assertEquals(listOf(MotionKind.FRAMES, MotionKind.IDLE, MotionKind.STOP), packets.map { it.kind })
        val first = packets.first()
        assertEquals(3, first.epoch)
        assertEquals(0xFFFF_FFFEL, first.seq)
        assertEquals(2, first.frames)
        val controls = FloatArray(MotionPacket.CONTROLS)
        first.copyFrame(0, controls)
        assertEquals(1f, controls[7], 0f)
        assertEquals(10 / 255f, controls[1], 0f)
        first.copyFrame(1, controls)
        assertEquals(128 / 255f, controls[8], 0f)
        assertEquals(4, packets.last().epoch)
    }

    @Test
    fun aCorruptStreamFails() {
        val corrupt = Buffer().write("584d0100".decodeHex())
        assertThrows(IOException::class.java) { MotionWire.read(corrupt) }
        val truncated = Buffer().write("424d01000100000000000201".decodeHex())
        assertThrows(IOException::class.java) { MotionWire.read(truncated) }
    }

    @Test
    fun aSilentOpenConnectionIsDroppedAtTheLimit() = runBlocking {
        val silent = ServerSocket(0)
        val accepted = async(Dispatchers.IO) { silent.accept().also { it.answerHeadersOnly() } }
        val http = testHttp(Store(ConnectionConfig(controlEndpoint = silent.endpoint(), bearerToken = "tok-1")))
        val stream = http.stream(Target.Control, StreamRequest("v1/player/motion", MotionWire.CONTENT_TYPE), MotionDecoder)
        val failure = withTimeout(SOCKET_WAIT) {
            runCatching { stream.silenceLimited(300.milliseconds).collect { } }.exceptionOrNull()
        }
        assertEquals("motion: station went silent", failure?.message)
        assertTrue(accepted.await().closedByPeer())
        silent.close()
    }

    private fun ServerSocket.endpoint(): ServerEndpoint =
        (ServerEndpoint.parse("http://127.0.0.1:$localPort") as EndpointParseResult.Valid).endpoint

    private fun Socket.answerHeadersOnly() {
        val lines = getInputStream().bufferedReader()
        generateSequence { lines.readLine() }.takeWhile { it.isNotEmpty() }.count()
        getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Type: ${MotionWire.CONTENT_TYPE}\r\n\r\n".toByteArray())
    }

    private fun Socket.closedByPeer(): Boolean = use {
        soTimeout = SOCKET_WAIT.toInt()
        runCatching { getInputStream().read() == -1 }.getOrDefault(false)
    }

    private companion object {
        const val SOCKET_WAIT = 5_000L
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun aSilentStationFailsWithAnIoErrorAfterTheLimit() = runTest {
        val packet = MotionPacket(MotionKind.IDLE, 1, 0)
        val seen = mutableListOf<MotionPacket>()
        var failure: Throwable? = null
        flow {
            emit(packet)
            awaitCancellation()
        }
            .silenceLimited(HttpMotionClient.SILENCE_LIMIT)
            .catch { failure = it }
            .collect(seen::add)
        assertEquals(listOf(packet), seen)
        assertEquals(IOException::class.java, failure?.javaClass)
        assertEquals(HttpMotionClient.SILENCE_LIMIT.inWholeMilliseconds, currentTime)
    }
}
