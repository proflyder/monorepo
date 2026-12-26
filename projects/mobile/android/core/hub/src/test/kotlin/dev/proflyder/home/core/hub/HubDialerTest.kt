package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.Denied
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GetNodeStatus
import agenthub.proto.channel.v1.NodeStatus
import agenthub.proto.channel.v1.Opened
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HubDialerTest {
    private val identity = TestKeys.identity()
    private val dialer = HubDialer(ConscryptPlatform(), Dispatchers.IO, timeout = 3.seconds)
    private val status: PeerSession.() -> Unit = {
        while (true) answer(read()) { setNodeStatus(NodeStatus.newBuilder().setNodeName("node")) }
    }

    @Test
    fun bothSidesSeeThePinnedKeysAndTheSameExporter() = runBlocking {
        TestPeer(serve = status).use { assertBothSidesAgree(it) }
    }

    private suspend fun assertBothSidesAgree(peer: TestPeer) {
        val exporter = CompletableDeferred<ByteArray>()
        val nodeKey = CompletableDeferred<ByteArray>()
        val result = dialer.useChannel(peer.node(), identity) { channel ->
            exporter.complete(channel.exporter)
            nodeKey.complete(channel.nodeKeySpki)
            nodeName(channel)
        }

        val session = peer.sessions.single()
        assertEquals(HubResult.Success("node"), result)
        assertArrayEquals(identity.publicKeySpki, session.clientKey)
        assertArrayEquals(session.exporter, exporter.await())
        assertArrayEquals(peer.identity.publicKeySpki, nodeKey.await())
        assertEquals(peer.node().serverName, session.serverName)
    }

    @Test
    fun everyConnectionHasItsOwnExporter() = runBlocking {
        TestPeer(serve = status).use { peer ->
            repeat(2) { dialer.useChannel(peer.node(), identity, ::nodeName) }

            assertFalse(peer.sessions[0].exporter.contentEquals(peer.sessions[1].exporter))
        }
    }

    @Test
    fun anotherNodeKeyIsRefusedBeforeAnyRequest() = runBlocking {
        TestPeer(serve = status).use { peer ->
            val result = dialer.useChannel(peer.node(TestKeys.identity().publicKeySpki), identity, ::nodeName)

            assertEquals(HubResult.Failed(HubFailure.NODE_KEY_MISMATCH), result)
            assertTrue(peer.sessions.isEmpty())
        }
    }

    @Test
    fun aClientKeyTheNodeDoesNotAcceptGetsNoAnswer() = runBlocking {
        val setup = PeerSetup(acceptedClient = TestKeys.identity().publicKeySpki)
        TestPeer(setup = setup, serve = status).use { peer ->
            val result = dialer.useChannel(peer.node(), identity, ::nodeName)

            assertTrue(result.toString(), result is HubResult.Failed)
            assertTrue(peer.sessions.isEmpty())
        }
    }

    @Test
    fun anOlderProtocolOrAnotherApplicationProtocolIsRefused() = runBlocking {
        listOf(PeerSetup(protocol = "TLSv1.2"), PeerSetup(alpn = "http/1.1")).forEach { setup ->
            TestPeer(setup = setup, serve = status).use { peer ->
                val result = dialer.useChannel(peer.node(), identity, ::nodeName)

                assertTrue(result.toString(), result is HubResult.Failed)
            }
        }
    }

    @Test
    fun aClosedPortIsUnreachableAndASilentPeerTimesOut() = runBlocking {
        val loopback = InetAddress.getByName("127.0.0.1")
        val free = ServerSocket(0, 1, loopback).use { it.localPort }
        assertEquals(HubResult.Failed(HubFailure.UNREACHABLE), dialer.useChannel(nodeAt(free), identity, ::nodeName))

        ServerSocket(0, 1, loopback).use { silent ->
            val hasty = HubDialer(ConscryptPlatform(), Dispatchers.IO, timeout = 300.milliseconds)
            val result = hasty.useChannel(nodeAt(silent.localPort), identity, ::nodeName)
            assertEquals(HubResult.Failed(HubFailure.TIMED_OUT), result)
        }
    }

    @Test
    fun theAlertOfTheRelayForAnUnknownNameMeansTheNodeIsOffline() = runBlocking {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { relay ->
            launch(Dispatchers.IO) { relay.accept().use(::refuseTheName) }

            assertEquals(HubResult.Failed(HubFailure.NODE_OFFLINE), dialer.useChannel(nodeAt(relay.localPort), identity, ::nodeName))
        }
    }

    private fun refuseTheName(client: Socket) {
        client.getInputStream().read(ByteArray(64 * 1024))
        client.getOutputStream().write(byteArrayOf(21, 3, 3, 0, 2, 2, 112))
        client.shutdownOutput()
        client.getInputStream().readAllBytes()
    }

    @Test
    fun everySocketIsWatchedBeforeItConnects() = runBlocking {
        val connected = CopyOnWriteArrayList<Boolean>()
        val watching = HubDialer(ConscryptPlatform(), Dispatchers.IO, liveness = { connected += it.isConnected })
        TestPeer(serve = status).use { watching.useChannel(it.node(), identity, ::nodeName) }

        assertEquals(listOf(false), connected)
    }

    @Test
    fun cancellingADialReturnsAtOnce() = runBlocking {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { assertCancelsAtOnce(it) }
    }

    private suspend fun assertCancelsAtOnce(silent: ServerSocket) = coroutineScope {
        val patient = HubDialer(ConscryptPlatform(), Dispatchers.IO, timeout = 60.seconds)
        val job = launch { patient.useChannel(nodeAt(silent.localPort), identity, ::nodeName) }
        async(Dispatchers.IO) { silent.accept() }.await().use { assertEndsAtOnce(job) }
    }

    private suspend fun assertEndsAtOnce(job: Job) {
        val spent = measureTime { withTimeout(5.seconds) { job.cancelAndJoin() } }
        assertTrue(spent < 5.seconds)
    }

    @Test
    fun bytesThatFollowOpenedReachTheApp() = runBlocking {
        TestPeer { openAndGreet() }.use { peer ->
            val opened = dialer.openApp(peer.node(), identity, "terminal") as HubResult.Success
            opened.value.use(::assertGreeted)
        }
    }

    private fun PeerSession.openAndGreet() {
        val request = read()
        answer(request) { setOpened(Opened.newBuilder().setRemainingS(60)) }
        output.write("hello ${request.openApp.appId}".toByteArray())
        output.flush()
        input.read()
    }

    private fun assertGreeted(app: AppStream) {
        assertEquals(60, app.remainingSeconds)
        assertEquals("hello terminal", String(app.input.readNBytes(14)))
    }

    @Test
    fun anAppWithoutAGrantIsDenied() = runBlocking {
        val peer = TestPeer { answer(read()) { setDenied(denied(DenyCode.DENY_CODE_NO_GRANT)) } }
        peer.use {
            val result = dialer.openApp(it.node(), identity, "terminal")

            assertEquals(HubResult.Denied(DenyCode.DENY_CODE_NO_GRANT, 0), result)
        }
    }

    private fun nodeAt(port: Int) =
        HubNode(RelayAddress("127.0.0.1", port), agenthub.protocol.KeyIds.digest(TestKeys.identity().publicKeySpki))

    private fun denied(code: DenyCode) = Denied.newBuilder().setCode(code)

    private suspend fun nodeName(channel: HubChannel): HubResult<String> =
        channel.request { setNodeStatus(GetNodeStatus.getDefaultInstance()) }.map { it.nodeStatus.nodeName }
}
