package dev.proflyder.home.feature.nodes.tap

import android.content.Intent
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.push.PushIntents
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NotificationTapsTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val record = NodesHarness.localRecord()
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record).also { application.harness = it }

    @Before
    fun setUp() = application.addLauncher()

    @After
    fun tearDown() = harness.close()

    @Test
    fun anAgentTapOpensTheStockAppWhileAccessIsOpen() {
        open()

        assertEquals("launch.$T3_APP_ID", tapped(TapIntents.agent(application, record.id)).action)
    }

    @Test
    fun anAgentTapOpensTheMachinePageInEveryOtherCase() {
        assertOpensPage(TapIntents.agent(application, record.id))

        open()
        listOf(StockAppState.MISSING, StockAppState.UNTRUSTED, StockAppState.UNKNOWN).forEach { state ->
            harness.apps.phoneApp = state
            assertOpensPage(TapIntents.agent(application, record.id))
        }
        harness.apps.phoneApp = StockAppState.READY
        harness.routes.changes.value = RelayRoute.VPN_OFF
        assertOpensPage(TapIntents.agent(application, record.id))
        harness.routes.changes.value = RelayRoute.OPEN
        assertOpensPage(TapIntents.agent(application, NodeFixtures.nodeId(2)), NodeFixtures.nodeId(2))
        harness.sessions.end(key)
        assertOpensPage(TapIntents.agent(application, record.id))
    }

    @Test
    fun anAccessTapOpensThePageWithARequestAndGrantsNothing() {
        assertOpensPage(TapIntents.access(application, key))

        assertEquals(key, harness.requests.waiting.value?.key)
        assertTrue(harness.gateway.orders.isEmpty())
    }

    @Test
    fun anAgentTapLeavesNoRequest() {
        tapped(TapIntents.agent(application, record.id))

        assertNull(harness.requests.waiting.value)
    }

    @Test
    fun aTapWithoutAMachineOpensNothing() {
        assertTrue(application.taps.targets(Intent(TapIntents.ACTION_AGENT).putExtra("node", "../x")).isEmpty())
    }

    private fun assertOpensPage(tap: Intent, nodeId: String = record.id) {
        val page = tapped(tap)
        assertEquals(NodesRoutes.node(nodeId), page.getStringExtra(PushIntents.EXTRA_DEEP_LINK))
        assertTrue(page.hasExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN))
    }

    private fun tapped(tap: Intent): Intent {
        val activity = Robolectric.buildActivity(NotificationTapActivity::class.java, tap).create().get()
        assertTrue(activity.isFinishing)
        return shadowOf(activity).nextStartedActivity
    }

    private fun open() = runBlocking<Unit> {
        harness.gateway.reading = HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant())))
        harness.sessions.follow(record, listOf(NodeFixtures.grant()))
        harness.session(key) { it?.link == SessionLink.LISTENING }
    }
}
