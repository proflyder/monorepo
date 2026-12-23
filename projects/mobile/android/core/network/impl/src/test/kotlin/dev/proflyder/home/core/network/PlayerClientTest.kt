package dev.proflyder.home.core.network

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.PlayerCommand
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class PlayerClientTest {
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

    private fun client() = HttpPlayerClient(
        testHttp(Store(ConnectionConfig(endpoint = endpoint(), controlEndpoint = endpoint(), bearerToken = "tok-1"))),
    )

    private fun fixture(name: String): String =
        checkNotNull(javaClass.getResource("/fixtures/player/$name.json")).readText()

    @Test
    fun aCommandIsSentOnceWhenTheReusedConnectionDies() = runBlocking {
        val client = client()
        server.enqueue(MockResponse().setBody("{}"))
        client.send(PlayerCommand.Next)
        server.enqueue(MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST))
        server.enqueue(MockResponse().setBody("{}"))

        assertTrue(client.send(PlayerCommand.Next) is Outcome.Failure)
        assertEquals(2, server.requestCount)
    }

    @Test
    fun stateMapsThePlayerAndAdvancesThePositionToServerTime() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("playing")))
        val player = (client().state() as Outcome.Success).value
        val request = server.takeRequest()
        assertEquals("/v1/player", request.path)
        assertEquals("Bearer tok-1", request.getHeader("Authorization"))
        assertEquals(PlaybackStatus.PLAYING, player.status)
        assertEquals("Song", player.title)
        assertEquals("Artist", player.artist)
        assertEquals(14_250L, player.positionMs)
        assertEquals(215_500L, player.durationMs)
        assertEquals(33, player.volume)
        assertEquals(PlayerAction.entries.toSet(), player.actions)
        assertTrue(player.active)
    }

    @Test
    fun aPausedTrackStaysActiveAndKeepsItsPosition() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("paused")))
        val player = (client().state() as Outcome.Success).value
        assertEquals(PlaybackStatus.PAUSED, player.status)
        assertEquals(87_000L, player.positionMs)
        assertTrue(player.active)
    }

    @Test
    fun playbackStatesMapByTheLoadedTrack() = runBlocking {
        val cases = listOf(
            "paused" to (PlaybackStatus.PAUSED to true),
            "idle_with_track" to (PlaybackStatus.PAUSED to true),
            "idle" to (PlaybackStatus.IDLE to false),
            "off" to (PlaybackStatus.OFF to false),
            "unavailable" to (PlaybackStatus.UNAVAILABLE to false),
        )
        cases.forEach { (name, expected) ->
            server.enqueue(MockResponse().setBody(fixture(name)))
            val player = (client().state() as Outcome.Success).value
            assertEquals(name, expected, player.status to player.active)
        }
    }

    @Test
    fun anUnavailablePlayerHasNoMedia() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture("unavailable")))
        val player = (client().state() as Outcome.Success).value
        assertEquals(PlaybackStatus.UNAVAILABLE, player.status)
        assertFalse(player.hasMedia)
    }

    @Test
    fun commandsPostTheWireShape() = runBlocking {
        val cases = listOf(
            PlayerCommand.PlayPause to "play_pause",
            PlayerCommand.Next to "next",
            PlayerCommand.Seek(61_500) to "seek",
            PlayerCommand.Volume(140) to "volume",
            PlayerCommand.Mute(true) to "mute",
        )
        cases.forEach { (command, wire) -> assertCommand(command, wire) }
    }

    private suspend fun assertCommand(command: PlayerCommand, wire: String) {
        server.enqueue(MockResponse().setBody(fixture("ack")))
        assertTrue(client().send(command) is Outcome.Success)
        val request = server.takeRequest()
        assertEquals("/v1/player/command", request.path)
        assertEquals("POST", request.method)
        assertEquals(fixture("command_$wire").trim(), request.body.readUtf8())
    }

    @Test
    fun artworkReturnsTheImageBytes() = runBlocking {
        server.enqueue(MockResponse().setHeader("Content-Type", "image/png").setBody(Buffer().write(byteArrayOf(1, 2, 3))))
        val bytes = (client().artwork("abc") as Outcome.Success).value
        assertEquals("/v1/player/artwork?v=abc", server.takeRequest().path)
        assertArrayEquals(byteArrayOf(1, 2, 3), bytes)
    }
}
