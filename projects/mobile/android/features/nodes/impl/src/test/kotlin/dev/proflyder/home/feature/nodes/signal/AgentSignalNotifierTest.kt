package dev.proflyder.home.feature.nodes.signal

import android.app.Notification
import android.app.NotificationManager
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.push.AgentSignal
import dev.proflyder.home.feature.push.AgentSignalKind
import dev.proflyder.home.feature.push.PushIntents
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AgentSignalNotifierTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val shown = shadowOf(application.getSystemService(NotificationManager::class.java))
    private val record = NodeFixtures.record()
    private val harness = NodesHarness(record)
    private var isAllowed = true
    private val permission = object : NotificationPermission {
        override fun granted(): Boolean = isAllowed
    }
    private val notifier =
        AgentSignalNotifier(application, harness.store, application.notifications, permission, CoroutineScope(Dispatchers.Unconfined))

    @After
    fun tearDown() = harness.close()

    @Test
    fun everyKindHasItsOwnTextAndTheNameOfTheMachine() {
        val texts = mapOf(
            AgentSignalKind.FINISHED to R.string.nodes_signal_finished,
            AgentSignalKind.FAILED to R.string.nodes_signal_failed,
            AgentSignalKind.NEEDS_APPROVAL to R.string.nodes_signal_needs_approval,
            AgentSignalKind.NEEDS_ANSWER to R.string.nodes_signal_needs_answer,
        )
        texts.forEach { (kind, text) -> assertShown(kind, application.getString(text)) }
    }

    private fun assertShown(kind: AgentSignalKind, text: String) {
        notifier.received(signal(kind))
        val extras = shown.allNotifications.single().extras
        assertEquals("studio", extras.getString(Notification.EXTRA_TITLE))
        assertEquals(text, extras.getString(Notification.EXTRA_TEXT))
    }

    @Test
    fun anAnsweredRequestRemovesItsNotificationOnly() {
        notifier.received(signal(AgentSignalKind.NEEDS_ANSWER))
        notifier.received(signal(AgentSignalKind.NEEDS_ANSWER, ref = "b".repeat(32)))
        notifier.received(signal(AgentSignalKind.RESOLVED))

        assertEquals(1, shown.size())
    }

    @Test
    fun anUnknownMachineOrAMissingPermissionShowsNothing() {
        notifier.received(signal(AgentSignalKind.FAILED, nodeId = NodeFixtures.nodeId(2)))
        isAllowed = false
        notifier.received(signal(AgentSignalKind.FAILED))

        assertTrue(shown.allNotifications.isEmpty())
    }

    @Test
    fun aTapOpensThePageOfTheMachine() {
        val launcher = android.content.ComponentName(application, "dev.proflyder.home.feature.nodes.NodesTestActivity")
        val packages = shadowOf(application.packageManager)
        val filter = android.content.IntentFilter(android.content.Intent.ACTION_MAIN)
        filter.addCategory(android.content.Intent.CATEGORY_LAUNCHER)
        packages.addActivityIfNotPresent(launcher)
        packages.addIntentFilterForActivity(launcher, filter)

        notifier.received(signal(AgentSignalKind.NEEDS_APPROVAL))

        val intent = shadowOf(shown.allNotifications.single().contentIntent).savedIntent
        assertEquals(NodesRoutes.node(record.id), intent.getStringExtra(PushIntents.EXTRA_DEEP_LINK))
        assertTrue(intent.hasExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN))
    }

    private fun signal(kind: AgentSignalKind, nodeId: String = record.id, ref: String = "a".repeat(32)) =
        AgentSignal(kind, nodeId, ref, occurredAtMillis = 1)
}
