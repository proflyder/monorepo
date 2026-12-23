package dev.proflyder.home.core.ui

import android.app.Dialog
import android.view.Window
import android.view.WindowManager
import androidx.fragment.app.FragmentActivity
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SecureScreenTest {
    private val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()

    @Test
    fun theWindowStaysSecureUntilTheLastSecretScreenLeaves() {
        val first = SecureScreen(activity.window)
        val second = SecureScreen(activity.window)
        first.onCreate(activity)
        second.onCreate(activity)

        first.onDestroy(activity)
        assertTrue(activity.window.secure)

        second.onDestroy(activity)
        assertFalse(activity.window.secure)
    }

    @Test
    fun aDialogIsHiddenFromCaptureOnItsOwnWindow() {
        val dialog = Dialog(activity)

        dialog.hideFromCapture()

        assertTrue(checkNotNull(dialog.window).secure)
        assertFalse(activity.window.secure)
    }

    private val Window.secure: Boolean
        get() = attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
}
