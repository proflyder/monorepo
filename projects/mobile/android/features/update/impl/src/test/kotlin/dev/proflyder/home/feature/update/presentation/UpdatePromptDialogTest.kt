package dev.proflyder.home.feature.update.presentation

import android.os.Looper
import android.view.LayoutInflater
import android.view.View
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.view.ContextThemeWrapper
import dev.proflyder.home.feature.update.AvailableUpdate
import dev.proflyder.home.feature.update.UpdateCenter
import dev.proflyder.home.feature.update.UpdatePhase
import dev.proflyder.home.feature.update.UpdateState
import dev.proflyder.home.feature.update.impl.databinding.DialogUpdatePromptBinding
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UpdatePromptDialogTest {
    private class FakeCenter : UpdateCenter {
        override val supported: Boolean = true
        override val state = MutableStateFlow(
            UpdateState(
                currentVersion = "0.1.0-old",
                phase = UpdatePhase.DOWNLOADING,
                available = AvailableUpdate("0.2.0-new", 2L, ""),
                progressPercent = 10,
                promptVisible = true,
            ),
        )

        override fun checkNow() = Unit

        override fun signIn() = Unit

        override fun install() = Unit

        override fun dismissPrompt() {
            state.value = state.value.copy(promptVisible = false)
        }
    }

    @Test
    fun aPromptClosedWithBackStaysClosedOnTheNextProgress() {
        val center = FakeCenter()
        val activity = Robolectric.buildActivity(AppCompatActivity::class.java)
        activity.get().setTheme(com.google.android.material.R.style.Theme_Material3_DayNight_NoActionBar)
        val dialog = UpdatePromptDialog(activity.setup().get(), center)
        dialog.render(center.state.value)
        val shown = ShadowDialog.getLatestDialog()
        assertTrue(shown.isShowing)

        shown.cancel()
        shadowOf(Looper.getMainLooper()).idle()
        center.state.value = center.state.value.copy(progressPercent = 20)
        dialog.render(center.state.value)

        assertFalse(shown.isShowing)
    }

    @Test
    fun aFinalStateHidesTheEarlierProgressText() {
        val center = FakeCenter()
        val context = ContextThemeWrapper(
            RuntimeEnvironment.getApplication(),
            com.google.android.material.R.style.Theme_Material3_DayNight_NoActionBar,
        )
        val binding = DialogUpdatePromptBinding.inflate(LayoutInflater.from(context))
        val content = UpdatePromptContent(context, binding, center)
        content.render(center.state.value)
        assertEquals(View.VISIBLE, binding.updateStatus.visibility)

        content.render(center.state.value.copy(phase = UpdatePhase.UP_TO_DATE))

        assertEquals(View.GONE, binding.updateStatus.visibility)
    }
}
