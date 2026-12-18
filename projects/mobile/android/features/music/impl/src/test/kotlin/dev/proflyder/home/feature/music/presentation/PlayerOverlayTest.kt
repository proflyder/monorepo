package dev.proflyder.home.feature.music.presentation

import android.os.Looper
import android.view.LayoutInflater
import android.view.View
import androidx.activity.ComponentActivity
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.bottomsheet.BottomSheetBehavior
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerOverlayBinding
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import dev.proflyder.home.core.designsystem.R as DesignR

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PlayerOverlayTest {
    private val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
    private val sheets = PlayerSheetState()
    private val binding = ViewPlayerOverlayBinding.inflate(LayoutInflater.from(ContextThemeWrapper(activity, DesignR.style.Base_Theme_Home)))
    private val view = FullPlayerView(binding)
    private val back = CollapseOnBack { sheets.show(PlayerSheet.COLLAPSED) }

    init {
        activity.setContentView(binding.root)
        activity.onBackPressedDispatcher.addCallback(activity, back)
        view.bind { sheets.show(if (it == MusicIntent.Expand) PlayerSheet.EXPANDED else PlayerSheet.COLLAPSED) }
    }

    @Test
    fun backCollapsesTheExpandedOverlayAndTheHiddenSheetGoesAway() {
        render()
        assertEquals(View.GONE, binding.root.visibility)
        sheets.show(PlayerSheet.EXPANDED)
        render()
        assertEquals(View.VISIBLE, binding.root.visibility)
        assertEquals(BottomSheetBehavior.STATE_EXPANDED, behavior().state)
        activity.onBackPressedDispatcher.onBackPressed()
        assertEquals(PlayerSheet.COLLAPSED, sheets.sheet.value)
        render()
        assertEquals(BottomSheetBehavior.STATE_HIDDEN, behavior().state)
        assertEquals(View.GONE, binding.root.visibility)
        assertEquals(false, back.isEnabled)
    }

    private fun render() {
        val sheet = sheets.sheet.value
        view.sheet.renderSheet(sheet)
        back.isEnabled = sheet == PlayerSheet.EXPANDED
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(2))
    }

    private fun behavior(): BottomSheetBehavior<View> = BottomSheetBehavior.from(binding.playerSheet)
}
