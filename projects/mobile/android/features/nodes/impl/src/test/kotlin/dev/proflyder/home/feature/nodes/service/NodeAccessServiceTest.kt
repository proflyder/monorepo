package dev.proflyder.home.feature.nodes.service

import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.impl.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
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
@Config(sdk = [35])
class NodeAccessServiceTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val record = NodesHarness.localRecord()
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record).also { application.harness = it }
    private val services = mutableListOf<ServiceController<NodeAccessService>>()

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() {
        harness.close()
        services.forEach { it.destroy() }
        Dispatchers.resetMain()
    }

    @Test
    fun anOpenAccessHasANotificationThatNamesTheMachineAndCanCloseIt() {
        open()
        val service = service()

        val shown = shadowOf(application.getSystemService(NotificationManager::class.java))
            .getNotification(NodeAccessService.NOTIFICATION_ID)
        assertEquals("studio", shown.extras.getString(Notification.EXTRA_TEXT))
        assertEquals(application.getString(R.string.nodes_close_access), shown.actions.single().title)
        val action = shadowOf(shown.actions.single().actionIntent).savedIntent.action
        assertEquals(NodeAccessService.ACTION_CLOSE, action)
        assertFalse(shadowOf(service).isStoppedBySelf)
    }

    @Test
    fun theServiceEndsWithTheLastSession() {
        open()
        val service = service()

        harness.sessions.end(key)

        awaitStopped { shadowOf(service).isStoppedBySelf }
    }

    @Test
    fun theCloseActionClosesTheAccessOnTheMachine() {
        open()
        service().onStartCommand(Intent(NodeAccessService.ACTION_CLOSE), 0, 2)

        assertNull(runBlocking { harness.session(key) { it == null } })
        awaitStopped { "close $T3_APP_ID" in harness.gateway.calls }
    }

    @Test
    fun theStarterRunsTheServiceOnlyWhenASessionExists() {
        val scope = kotlinx.coroutines.CoroutineScope(Dispatchers.Unconfined)
        NodeAccessServiceStarter(application, harness.sessions, harness.logger, scope).start()
        assertNull(shadowOf(application).nextStartedService)

        open()

        val started = shadowOf(application).nextStartedService
        assertEquals(NodeAccessService::class.java.name, started.component?.className)
    }

    private fun open() = harness.sessions.follow(record, listOf(NodeFixtures.grant()))

    private fun service(): NodeAccessService =
        Robolectric.buildService(NodeAccessService::class.java).also { services += it }.create().startCommand(0, 1).get()

    private fun awaitStopped(isReached: () -> Boolean) {
        val limit = System.nanoTime() + NodesHarness.LIMIT.inWholeNanoseconds
        while (!isReached() && System.nanoTime() < limit) Thread.sleep(5)
        assertTrue(isReached())
    }
}
