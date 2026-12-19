package dev.proflyder.home.feature.settings.presentation

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.feature.settings.impl.R
import dev.proflyder.home.feature.settings.impl.databinding.FragmentSettingsBinding
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import dev.proflyder.home.core.designsystem.R as DesignR

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-night-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SettingsHubIconTintTest {
    @Test
    fun everyHubRowIconUsesThePrimaryTintInTheDarkTheme() {
        assertHubIconsShareThePrimaryTint("settings-hub-icons-dark.png")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-notnight-xxhdpi")
    fun everyHubRowIconUsesThePrimaryTintInTheLightTheme() {
        assertHubIconsShareThePrimaryTint("settings-hub-icons-light.png")
    }

    private fun assertHubIconsShareThePrimaryTint(png: String) {
        val themed = ContextThemeWrapper(RuntimeEnvironment.getApplication(), DesignR.style.Base_Theme_Home)
        val binding = FragmentSettingsBinding.inflate(LayoutInflater.from(themed))
        binding.settingsSectionApp.visibility = View.VISIBLE
        binding.settingsUpdates.visibility = View.VISIBLE
        val content = binding.root.getChildAt(0)
        render(content, png)

        val iconSize = themed.resources.getDimensionPixelSize(R.dimen.settings_row_icon)
        val icons = imageViews(content).filter { it.layoutParams.width == iconSize }
        val primary = MaterialColors.getColor(themed, androidx.appcompat.R.attr.colorPrimary, javaClass.simpleName)

        assertEquals(HUB_ROWS, icons.size)
        assertEquals(List(icons.size) { primary }, icons.map { it.imageTintList?.defaultColor })
    }

    private fun imageViews(view: View): List<ImageView> = when (view) {
        is ImageView -> listOf(view)
        is ViewGroup -> (0 until view.childCount).flatMap { imageViews(view.getChildAt(it)) }
        else -> emptyList()
    }

    private fun render(content: View, name: String) {
        val width = (WIDTH_DP * content.resources.displayMetrics.density).toInt()
        content.measure(
            View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED),
        )
        content.layout(0, 0, content.measuredWidth, content.measuredHeight)
        val bitmap = Bitmap.createBitmap(content.measuredWidth, content.measuredHeight, Bitmap.Config.ARGB_8888)
        bitmap.eraseColor(MaterialColors.getColor(content, android.R.attr.colorBackground))
        content.draw(Canvas(bitmap))
        val dir = System.getenv("TEST_UNDECLARED_OUTPUTS_DIR") ?: return
        File(dir).mkdirs()
        File(dir, name).outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private companion object {
        const val HUB_ROWS = 10
        const val WIDTH_DP = 411
    }
}
