package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.Denied
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GetNodeStatus
import agenthub.proto.channel.v1.NodeStatus
import agenthub.proto.channel.v1.Opened
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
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
        TestPeer(serve = status).use { peer ->
            val exporter = CompletableDeferred<ByteArray>()
            val result = dialer.useChannel(peer.node(), identity) { channel ->
                exporter.complete(channel.exporter)
                nodeName(channel)
            }

            assertEquals(HubResult.Success("node"), result)
            assertArrayEquals(identity.publicKeySpki, peer.sessions.single().clientKey)
            assertArrayEquals(peer.sessions.single().exporter, exporter.await())
            assertEquals(peer.node().serverName, peer.sessions.single().serverName)
        }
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
    fun cancellingADialReturnsAtOnce() = runBlocking {
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { silent ->
            val patient = HubDialer(ConscryptPlatform(), Dispatchers.IO, timeout = 60.seconds)
            val job = launch { patient.useChannel(nodeAt(silent.localPort), identity, ::nodeName) }
            val accepted = async(Dispatchers.IO) { silent.accept() }.await()

            val spent = measureTime { withTimeout(5.seconds) { job.cancelAndJoin() } }

            assertTrue(spent < 5.seconds)
            accepted.close()
        }
    }

    @Test
    fun bytesThatFollowOpenedReachTheApp() = runBlocking {
        val peer = TestPeer {
            val request = read()
            answer(request) { setOpened(Opened.newBuilder().setRemainingS(60)) }
            output.write("hello ${request.openApp.appId}".toByteArray())
            output.flush()
            input.read()
        }
        peer.use {
            val opened = dialer.openApp(it.node(), identity, "terminal") as HubResult.Success

            assertEquals(60, opened.value.remainingSeconds)
            assertEquals("hello terminal", String(opened.value.input.readNBytes(14)))
            opened.value.close()
        }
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
