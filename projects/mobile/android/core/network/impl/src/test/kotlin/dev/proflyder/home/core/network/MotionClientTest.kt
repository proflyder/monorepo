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
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okio.Buffer
import okio.ByteString.Companion.decodeHex
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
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
}
