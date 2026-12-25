package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.Denied
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GetNodeStatus
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.LockResult
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class HubChannelTest {
    private val dialer = HubDialer(ConscryptPlatform(), Dispatchers.IO)

    @Test
    fun requestsAreNumberedAndCarryTheVersionRange() = runBlocking {
        val ids = mutableListOf<Long>()
        val peer = TestPeer {
            repeat(2) {
                val request = read()
                ids += request.requestId
                answer(request) { setLock(LockResult.newBuilder().setClosedGrants(request.versions.max)) }
            }
        }
        peer.use {
            val result = dialer.useChannel(it.node(), TestKeys.identity()) { channel ->
                ask(channel)
                ask(channel)
            }

            assertEquals(1, (result as HubResult.Success).value.lock.closedGrants)
            assertEquals(listOf(1L, 2L), ids)
        }
    }

    @Test
    fun anAnswerToAnotherRequestOrInAnUnknownVersionBreaksTheChannel() = runBlocking {
        val lock = LockResult.getDefaultInstance()
        assertBroken { setRequestId(99).setLock(lock) }
        assertBroken { setVersion(2).setLock(lock) }
        assertBroken { setVersion(0).setLock(lock) }
        assertBroken { }
        assertBroken { setDenied(Denied.getDefaultInstance()) }
        assertBroken { setRequestId(99).setDenied(Denied.newBuilder().setCode(DenyCode.DENY_CODE_LOCKED)) }
    }

    @Test
    fun aDenialKeepsItsReasonAndTheChannelStaysUsable() = runBlocking {
        val peer = TestPeer {
            answer(read()) { setDenied(Denied.newBuilder().setCode(DenyCode.DENY_CODE_RATE_LIMITED).setRetryAfterS(7)) }
            answer(read()) { setLock(LockResult.getDefaultInstance()) }
        }
        peer.use {
            val second = dialer.useChannel(it.node(), TestKeys.identity()) { channel ->
                assertEquals(HubResult.Denied(DenyCode.DENY_CODE_RATE_LIMITED, 7), ask(channel))
                ask(channel).map(GuardFrame::getResponseCase)
            }

            assertEquals(HubResult.Success(GuardFrame.ResponseCase.LOCK), second)
        }
    }

    @Test
    fun aMissingAnswerTimesOutAndAClosedPeerIsReported() = runBlocking {
        TestPeer { input.read(ByteArray(64)).also { Thread.sleep(2_000) } }.use {
            val result = dialer.useChannel(it.node(), TestKeys.identity()) { channel ->
                channel.request(200.milliseconds) { setNodeStatus(GetNodeStatus.getDefaultInstance()) }
            }
            assertEquals(HubResult.Failed(HubFailure.TIMED_OUT), result)
        }
        TestPeer { read() }.use {
            val result = dialer.useChannel(it.node(), TestKeys.identity(), ::ask)
            assertEquals(HubResult.Failed(HubFailure.CLOSED), result)
        }
    }

    @Test
    fun anOversizedFrameIsRefusedFromItsLength() = runBlocking {
        TestPeer { announceHugeFrame() }.use {
            val result = dialer.useChannel(it.node(), TestKeys.identity(), ::ask)

            assertEquals(HubResult.Failed(HubFailure.PROTOCOL), result)
        }
    }

    private fun PeerSession.announceHugeFrame() {
        read()
        output.write(byteArrayOf(0x7f, 0, 0, 0))
        output.flush()
        input.read()
    }

    private suspend fun assertBroken(fill: GuardFrame.Builder.() -> Unit) {
        val peer = TestPeer { answer(read()) { fill() } }
        peer.use {
            val result = dialer.useChannel(it.node(), TestKeys.identity(), ::ask)

            assertEquals(HubResult.Failed(HubFailure.PROTOCOL), result)
        }
    }

    private suspend fun ask(channel: HubChannel): HubResult<GuardFrame> =
        channel.request { setNodeStatus(GetNodeStatus.getDefaultInstance()) }
}
