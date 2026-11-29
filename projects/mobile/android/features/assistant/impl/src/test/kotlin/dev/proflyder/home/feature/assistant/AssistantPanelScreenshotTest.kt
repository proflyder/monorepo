package dev.proflyder.home.feature.assistant

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.View
import androidx.appcompat.view.ContextThemeWrapper
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.designsystem.R as DesignSystemR
import dev.proflyder.home.core.designsystem.list.StickyHeadersLayoutManager
import dev.proflyder.home.core.theme.AppTheme
import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import dev.proflyder.home.core.ui.BaseAdapterCallback
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelAdapter
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelRow
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelRows
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelSection
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "ru-w411dp-h891dp-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class AssistantPanelScreenshotTest {
    private fun themed(): Context {
        val base = ContextThemeWrapper(RuntimeEnvironment.getApplication(), DesignSystemR.style.Base_Theme_Home)
        base.theme.applyStyle(AppTheme.EMERALD.overlayRes, true)
        return base
    }

    private fun render(name: String, rowsOf: (AssistantPanelRows) -> List<AssistantPanelRow>): RecyclerView {
        val context = themed()
        val list = RecyclerView(context)
        list.layoutManager = StickyHeadersLayoutManager(context)
        val adapter = AssistantPanelAdapter(BaseAdapterCallback())
        list.adapter = adapter
        list.addFullWidthRows()
        list.setPadding(0, PADDING, 0, PADDING)
        list.setBackgroundColor(MaterialColors.getColor(list, com.google.android.material.R.attr.colorSurface))
        adapter.submitList(rowsOf(AssistantPanelRows(context)))
        shadowOf(Looper.getMainLooper()).idle()
        val width = (WIDTH_DP * context.resources.displayMetrics.density).toInt()
        val height = (HEIGHT_DP * context.resources.displayMetrics.density).toInt()
        list.measure(exactly(width), exactly(height))
        list.layout(0, 0, width, height)
        save(name, list, width, height)
        return list
    }

    private fun save(name: String, view: View, width: Int, height: Int) {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        val dir = System.getenv("TEST_UNDECLARED_OUTPUTS_DIR") ?: return
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, QUALITY, it) }
    }

    private fun exactly(size: Int): Int = View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY)

    private fun section(section: AssistantPanelSection): (AssistantPanelRows) -> List<AssistantPanelRow> =
        { it.section(section, AssistantPanelFixtures.state) }

    private val report: (AssistantPanelRows) -> List<AssistantPanelRow> = { it.report(AssistantPanelFixtures.reports.reports.first()) }

    @Test
    fun overviewLight() = assertEquals(5, render("assistant-overview-light") { it.overview() }.adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun overviewDark() = assertEquals(5, render("assistant-overview-dark") { it.overview() }.adapter?.itemCount)

    @Test
    fun assistantsLight() =
        assertEquals(8, render("assistant-assistants-light") { it.overview(AssistantPanelFixtures.assistants) }.adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun assistantsDark() =
        assertEquals(8, render("assistant-assistants-dark") { it.overview(AssistantPanelFixtures.assistants) }.adapter?.itemCount)

    @Test
    fun agentsLight() = assertEquals(4, render("assistant-agents-light", section(AssistantPanelSection.AGENTS)).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun agentsDark() = assertEquals(4, render("assistant-agents-dark", section(AssistantPanelSection.AGENTS)).adapter?.itemCount)

    @Test
    fun reportsLight() = assertEquals(2, render("assistant-reports-light", section(AssistantPanelSection.REPORTS)).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun reportsDark() = assertEquals(2, render("assistant-reports-dark", section(AssistantPanelSection.REPORTS)).adapter?.itemCount)

    @Test
    fun reportLight() = assertEquals(2, render("assistant-report-light", report).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun reportDark() = assertEquals(2, render("assistant-report-dark", report).adapter?.itemCount)

    @Test
    fun voiceLight() = assertEquals(7, render("assistant-voice-light", section(AssistantPanelSection.VOICE)).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun voiceDark() = assertEquals(7, render("assistant-voice-dark", section(AssistantPanelSection.VOICE)).adapter?.itemCount)

    private val toolset: (AssistantPanelRows) -> List<AssistantPanelRow> = { it.toolset(AssistantPanelFixtures.toolsets.named("browser")) }

    @Test
    fun toolsetsLight() = assertEquals(3, render("assistant-toolsets-light", section(AssistantPanelSection.TOOLSETS)).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun toolsetsDark() = assertEquals(3, render("assistant-toolsets-dark", section(AssistantPanelSection.TOOLSETS)).adapter?.itemCount)

    @Test
    fun toolsetLight() = assertEquals(6, render("assistant-toolset-light", toolset).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun toolsetDark() = assertEquals(6, render("assistant-toolset-dark", toolset).adapter?.itemCount)

    @Test
    fun skillsLight() = assertEquals(7, render("assistant-skills-light", section(AssistantPanelSection.SKILLS)).adapter?.itemCount)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun skillsDark() = assertEquals(7, render("assistant-skills-dark", section(AssistantPanelSection.SKILLS)).adapter?.itemCount)

    private companion object {
        const val PADDING = 48
        const val WIDTH_DP = 411
        const val HEIGHT_DP = 891
        const val QUALITY = 100
    }
}
