package dev.proflyder.home.feature.nodes.service

import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import agenthub.proto.channel.v1.EnrolmentPrepared
import com.google.protobuf.ByteString
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.enrol.EnrolStage
import dev.proflyder.home.feature.nodes.enrol.Invite
import dev.proflyder.home.feature.nodes.guard
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ServiceController
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class EnrolmentServiceTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val answer = CompletableDeferred<HubResult<agenthub.proto.channel.v1.GuardFrame>>()
    private val harness = NodesHarness().also { application.harness = it }
    private val run = harness.run
    private val services = mutableListOf<ServiceController<EnrolmentService>>()

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        harness.hub.serve = { if (it.hasPrepareEnrolment()) prepared() else answer.await() }
    }

    @After
    fun tearDown() {
        harness.close()
        services.forEach { it.destroy() }
        Dispatchers.resetMain()
    }

    @Test
    fun theNotificationShowsTheCodeAndCanCancel() {
        val code = startedCode()
        val service = service()

        val shown = shadowOf(application.getSystemService(NotificationManager::class.java))
            .getNotification(EnrolmentService.NOTIFICATION_ID)
        assertEquals("Code ${code.take(4)} ${code.drop(4)}", shown.extras.getString(Notification.EXTRA_TITLE))
        assertEquals("Cancel", shown.actions.single().title)
        assertFalse(shadowOf(service).isStoppedBySelf)

        service.onStartCommand(shadowOf(shown.actions.single().actionIntent).savedIntent, 0, 2)

        assertEquals(EnrolStage.Idle, run.stage.value)
        assertTrue(shadowOf(service).isStoppedBySelf)
    }

    @Test
    fun theServiceEndsWithTheOutcome() {
        startedCode()
        val service = service()

        answer.complete(HubResult.Failed(HubFailure.CLOSED))

        val stage = runBlocking { withTimeout(NodesHarness.LIMIT) { run.stage.first { it is EnrolStage.Ended } } }
        assertEquals(EnrolStage.Ended(EnrolOutcome.ConnectionLost), stage)
        awaitStopped(service)
    }

    @Test
    fun aServiceStartedAfterTheEndStopsAtOnce() = assertTrue(shadowOf(service()).isStoppedBySelf)

    @Test
    fun theStarterRunsTheServiceOnlyDuringAnEnrolment() {
        EnrolmentServiceStarter(application, run, FakeAppLogger(), CoroutineScope(Dispatchers.Unconfined)).start()
        assertNull(shadowOf(application).nextStartedService)

        startedCode()

        assertEquals(EnrolmentService::class.java.name, shadowOf(application).nextStartedService.component?.className)
    }

    private fun startedCode(): String {
        run.start(checkNotNull(Invite.parse(ContractFixtures.enrolment("invite"))))
        val stage = runBlocking {
            withTimeout(NodesHarness.LIMIT) { run.stage.first { (it as? EnrolStage.Running)?.code != null } }
        }
        return checkNotNull((stage as EnrolStage.Running).code)
    }

    private fun prepared(): HubResult<agenthub.proto.channel.v1.GuardFrame> =
        guard { setEnrolmentPrepared(EnrolmentPrepared.newBuilder().setNonce(ByteString.copyFrom(ByteArray(32)))) }

    private fun service(): EnrolmentService = Robolectric.buildService(EnrolmentService::class.java, Intent())
        .also { services += it }.create().startCommand(0, 1).get()

    private fun awaitStopped(service: EnrolmentService) {
        val limit = System.nanoTime() + NodesHarness.LIMIT.inWholeNanoseconds
        while (!shadowOf(service).isStoppedBySelf && System.nanoTime() < limit) Thread.sleep(5)
        assertTrue(shadowOf(service).isStoppedBySelf)
    }
}
