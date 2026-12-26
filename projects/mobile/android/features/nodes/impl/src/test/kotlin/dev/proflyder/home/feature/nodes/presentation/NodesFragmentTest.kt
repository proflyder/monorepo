package dev.proflyder.home.feature.nodes.presentation

import android.content.ClipData
import android.content.ClipboardManager
import android.content.DialogInterface
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import dev.proflyder.home.core.designsystem.PillSegments
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesTestActivity
import dev.proflyder.home.feature.nodes.NodesTestApplication
import dev.proflyder.home.feature.nodes.enrol.InviteInbox
import dev.proflyder.home.feature.nodes.impl.R
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en-w411dp-h891dp")
class NodesFragmentTest {
    private val application = RuntimeEnvironment.getApplication() as NodesTestApplication
    private val harness = NodesHarness(NodeFixtures.record())
    private var controller: ActivityController<NodesTestActivity>? = null

    @After
    fun tearDown() {
        controller?.pause()?.stop()?.destroy()
        harness.close()
    }

    @Test
    fun theListAsksBeforeItStopsEveryMachine() {
        val screen = show(MachinesFragment(), MachinesViewModel(harness.board, harness.clock))
        until { screen.findText("studio") != null }
        checkNotNull(screen.findText("Stop all access")).performClick()
        until { ShadowDialog.getLatestDialog() != null }
        assertFalse(harness.gateway.calls.any { it.startsWith("lock") })

        (ShadowDialog.getLatestDialog() as AlertDialog).getButton(DialogInterface.BUTTON_POSITIVE).performClick()

        until { "lock studio" in harness.gateway.calls }
    }

    @Test
    fun theMachinePageShowsItsTabsAndOrdersAccess() {
        val screen = show(NodeFragment(), NodeViewModel(NodeFixtures.nodeId(), harness.services))
        until { screen.findText("Open access") != null }
        assertEquals(View.VISIBLE, screen.findViewById<PillSegments>(R.id.node_tabs).visibility)

        checkNotNull(screen.findText("Open access")).performClick()
        until { harness.gateway.orders.size == 1 }

        screen.findViewById<PillSegments>(R.id.node_tabs).getChildAt(2).performClick()
        until { screen.findText("No events yet") != null }
    }

    @Test
    fun aPastedInviteIsShownAndABadOneIsExplained() {
        val clipboard = application.getSystemService(ClipboardManager::class.java)
        clipboard.setPrimaryClip(ClipData.newPlainText("", "agenthub1:broken"))
        val screen = show(EnrolFragment(), EnrolViewModel(harness.enroller, harness.run, InviteInbox()))

        screen.findViewById<View>(R.id.enrol_paste).performClick()
        until { screen.findViewById<View>(R.id.enrol_start).isEnabled }
        screen.findViewById<View>(R.id.enrol_start).performClick()

        until { screen.findText("This is not a valid invite") != null }
        assertNotNull(screen.findText("agenthub1:broken"))
        assertTrue(harness.hub.nodes.isEmpty())
    }

    private fun show(fragment: Fragment, viewModel: androidx.lifecycle.ViewModel): View {
        application.viewModel = viewModel
        val activity = Robolectric.buildActivity(NodesTestActivity::class.java).setup().also { controller = it }.get()
        activity.supportFragmentManager.beginTransaction().add(android.R.id.content, fragment).commitNow()
        return fragment.requireView()
    }

    private fun until(isReached: () -> Boolean) {
        val limit = System.nanoTime() + NodesHarness.LIMIT.inWholeNanoseconds
        while (!settled(isReached) && System.nanoTime() < limit) Thread.sleep(5)
        assertTrue(isReached())
    }

    private fun settled(isReached: () -> Boolean): Boolean {
        shadowOf(Looper.getMainLooper()).idle()
        return isReached()
    }

    private fun View.findText(text: String): View? = everyView().filterIsInstance<TextView>().firstOrNull { it.isShown && it.text.toString() == text }

    private fun View.everyView(): Sequence<View> = sequence {
        yield(this@everyView)
        val group = this@everyView as? ViewGroup ?: return@sequence
        for (index in 0 until group.childCount) yieldAll(group.getChildAt(index).everyView())
    }
}
