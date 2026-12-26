package dev.proflyder.home.feature.nodes.tap

import android.app.Notification
import android.app.NotificationManager
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import java.net.Socket
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class AccessPromptsTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val manager = application.getSystemService(NotificationManager::class.java)
    private val shown = shadowOf(manager)
    private val record = NodesHarness.localRecord()
    private val other = NodeFixtures.record(2, "laptop")
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record, other).also { application.harness = it }
    private val prompts = application.prompts

    @After
    fun tearDown() {
        application.promptScope.cancel()
        harness.close()
    }

    @Test
    fun aRefusedConnectionAsksOnceAndOpensNothing() = runBlocking {
        prompts.start()
        harness.sessions.keepAddresses(listOf(record))
        withTimeout(NodesHarness.LIMIT) { while (shown.size() == 0) connect() }
        repeat(5) { connect() }

        val extras = shown.allNotifications.single().extras
        assertEquals("Open access to studio?", extras.getString(Notification.EXTRA_TITLE))
        assertFalse(extras.getString(Notification.EXTRA_TEXT).orEmpty().contains("T3"))
        assertTrue(harness.sessions.state.value.isEmpty())
        assertTrue(harness.gateway.orders.isEmpty())
        assertTrue(harness.gateway.calls.isEmpty())
    }

    @Test
    fun everyMachineHasItsOwnQuestion() {
        prompts.ask(key)
        prompts.ask(key)
        prompts.ask(SessionKey(other.id, T3_APP_ID))

        assertEquals(2, shown.size())
    }

    @Test
    fun aDismissedQuestionStaysAwayForTenMinutes() {
        prompts.ask(key)
        dismiss()

        harness.clock.advanceMillis(10.minutes.inWholeMilliseconds - 1)
        prompts.ask(key)
        assertEquals(0, shown.size())
        prompts.ask(SessionKey(other.id, T3_APP_ID))
        assertEquals(1, shown.size())

        harness.clock.advanceMillis(1)
        prompts.ask(key)
        assertEquals(2, shown.size())
    }

    @Test
    fun openAccessRemovesTheQuestionAndAsksNoMore() {
        prompts.start()
        prompts.ask(key)
        harness.sessions.follow(record, listOf(NodeFixtures.grant()))
        assertEquals(0, shown.size())

        prompts.ask(key)
        assertEquals(0, shown.size())
    }

    @Test
    fun aForgottenMachineTakesItsQuestionAlong() {
        prompts.start()
        prompts.ask(key)
        harness.store.records.value = listOf(other)

        assertEquals(0, shown.size())
        prompts.ask(key)
        assertEquals(0, shown.size())
    }

    @Test
    fun withoutTheTrustedAppOrThePermissionThereIsNoQuestionYet() {
        harness.apps.phoneApp = StockAppState.UNTRUSTED
        prompts.ask(key)
        harness.apps.phoneApp = StockAppState.READY
        application.isAllowed = false
        prompts.ask(key)
        assertEquals(0, shown.size())

        application.isAllowed = true
        prompts.ask(key)
        assertEquals(1, shown.size())
    }

    private fun dismiss() {
        val dismissal = shadowOf(shown.allNotifications.single().deleteIntent).savedIntent
        manager.cancelAll()
        AccessPromptDismissal().onReceive(application, dismissal)
    }

    private suspend fun connect() {
        val address = checkNotNull(record.loopback(T3_APP_ID))
        withContext(Dispatchers.IO) {
            runCatching { Socket(address.address, address.port).use { it.getInputStream().read() } }
        }
        delay(10)
    }
}
