package dev.proflyder.home.feature.nodes.enrol

import agenthub.proto.channel.v1.EnrolmentPrepared
import agenthub.proto.channel.v1.GuardFrame
import com.google.protobuf.ByteString
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.FakeHub
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.FakeNodeStore
import dev.proflyder.home.feature.nodes.guard
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class EnrolmentRunTest {
    private val answer = CompletableDeferred<HubResult<GuardFrame>>()
    private val hub = FakeHub { if (it.hasPrepareEnrolment()) prepared() else answer.await() }
    private val invite = checkNotNull(Invite.parse(ContractFixtures.enrolment("invite")))

    @Test
    fun itEndsWithTheLifetimeOfTheInvite() = runTest {
        val run = started()
        advanceTimeBy(5.minutes)
        assertNotNull((run.stage.value as EnrolStage.Running).code)

        runCurrent()

        assertEquals(EnrolStage.Ended(EnrolOutcome.Expired), run.stage.value)
    }

    @Test
    fun aLostConnectionIsItsOutcomeAndIsTakenOnce() = runTest {
        val run = started()
        answer.complete(HubResult.Failed(HubFailure.CLOSED))
        runCurrent()

        val ended = EnrolStage.Ended(EnrolOutcome.ConnectionLost)
        assertEquals(ended, run.stage.value)
        assertTrue(run.take(ended))
        assertEquals(EnrolStage.Idle, run.stage.value)
        assertEquals(false, run.take(ended))
    }

    @Test
    fun aCancelledRunCannotEndTheNextOne() = runTest {
        val run = started()
        run.cancel()
        assertEquals(EnrolStage.Idle, run.stage.value)
        run.start(invite)
        advanceTimeBy(1.minutes)

        assertEquals(2, (run.stage.value as EnrolStage.Running).number)
    }

    private fun TestScope.started(): EnrolmentRun {
        val enroller = Enroller(hub, FakeNodeKeys(), FakeNodeStore(), FakeAppLogger(), StandardTestDispatcher(testScheduler))
        return EnrolmentRun(enroller, backgroundScope).also {
            it.start(invite)
            runCurrent()
        }
    }

    private fun prepared(): HubResult<GuardFrame> =
        guard { setEnrolmentPrepared(EnrolmentPrepared.newBuilder().setNonce(ByteString.copyFrom(ByteArray(32)))) }
}
