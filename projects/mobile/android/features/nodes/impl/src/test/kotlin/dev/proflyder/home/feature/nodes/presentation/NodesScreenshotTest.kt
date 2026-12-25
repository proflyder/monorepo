package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.Role
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.color.MaterialColors
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentEnrolBinding
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentMachinesBinding
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentNodeBinding
import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class NodesScreenshotTest {
    @Test
    fun theMachineList() = ScreenStates.lists.forEach { (name, state) -> renderAll(name) { machines(it, state) } }

    @Test
    fun theMachinePage() = ScreenStates.pages.forEach { (name, state) -> renderAll(name) { page(it, state) } }

    @Test
    fun theEnrolment() = ScreenStates.enrolments.forEach { (name, state) -> renderAll(name) { enrolment(it, state) } }

    @Test
    fun theApproval() = mapOf(
        "approval-owner" to ApprovalTextsTest.statement(Role.ROLE_OWNER),
        "approval-assistant" to ApprovalTextsTest.assistantStatement(),
    ).forEach { (name, statement) -> renderAll(name) { approval(it, statement) } }

    private fun approval(context: Context, statement: GrantStatement): View {
        val prompt = ApprovalTexts(NodeTexts(context)).of("studio", statement) { "home" }
        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle(prompt.title)
            .setMessage("${prompt.subtitle}\n${prompt.description}")
            .setNegativeButton(prompt.cancel, null)
            .create()
        dialog.create()
        val content = checkNotNull(dialog.window).decorView
        (content.parent as? ViewGroup)?.removeView(content)
        return content
    }

    private fun machines(context: Context, state: MachinesUiState): View {
        val binding = FragmentMachinesBinding.inflate(LayoutInflater.from(context))
        val adapter = NodeRowsAdapter<MachinesIntent> {}
        binding.machinesList.adapter = adapter
        binding.machinesList.addFullWidthRows()
        adapter.submitList(MachineRows(NodeTexts(context)).of(state))
        show(binding.machinesProgress, false)
        show(binding.machinesEmpty, state.nodes.orEmpty().isEmpty())
        return binding.root
    }

    private fun page(context: Context, state: NodeUiState): View {
        val binding = FragmentNodeBinding.inflate(LayoutInflater.from(context))
        val adapter = NodeRowsAdapter<NodeIntent> {}
        binding.nodeList.adapter = adapter
        binding.nodeList.addFullWidthRows()
        binding.nodeName.text = state.node?.name
        binding.nodeTabs.setLabels(listOf(R.string.nodes_access, R.string.nodes_clients, R.string.nodes_history).map(context::getString))
        binding.nodeTabs.select(state.tab.ordinal)
        show(binding.nodeTabs, true)
        adapter.submitList(NodeScreenRows(NodeTexts(context)).of(state))
        return binding.root
    }

    private fun show(view: View, isShown: Boolean) {
        view.visibility = if (isShown) View.VISIBLE else View.GONE
    }

    private fun enrolment(context: Context, state: EnrolUiState): View {
        val binding = FragmentEnrolBinding.inflate(LayoutInflater.from(context))
        binding.enrolInvite.setText(state.invite)
        EnrolView(binding, EnrolTexts(NodeTexts(context))).render(state)
        return binding.root
    }

    private fun renderAll(name: String, screen: (Context) -> View) = VARIANTS.forEach { (suffix, qualifiers) ->
        val bitmap = picture(qualifiers, screen)
        assertTrue(name, coloursOf(bitmap) > 2)
        save(bitmap, "$name-$suffix.png")
    }

    private fun picture(qualifiers: String, screen: (Context) -> View): Bitmap {
        RuntimeEnvironment.setQualifiers(qualifiers)
        val context = themed()
        val view = screen(context)
        shadowOf(Looper.getMainLooper()).idle()
        return render(FrameLayout(context).apply { addView(view) })
    }

    private fun themed(): Context {
        val base = com.google.android.material.R.style.Theme_Material3_DayNight_NoActionBar
        val application = RuntimeEnvironment.getApplication()
        val themed = ContextThemeWrapper(application.createConfigurationContext(application.resources.configuration), base)
        return ContextThemeWrapper(themed, dev.proflyder.home.core.theme.R.style.ThemeOverlay_Home_Neon)
    }

    private fun render(view: View): Bitmap {
        view.setBackgroundColor(MaterialColors.getColor(view, com.google.android.material.R.attr.colorSurface))
        val metrics = view.resources.displayMetrics
        val width = (WIDTH_DP * metrics.density).toInt()
        val height = (HEIGHT_DP * metrics.density).toInt()
        view.measure(exactly(width), exactly(height))
        view.layout(0, 0, width, height)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun coloursOf(bitmap: Bitmap): Int = (0 until bitmap.height step SAMPLE).flatMap { y ->
        (0 until bitmap.width step SAMPLE).map { x -> bitmap.getPixel(x, y) }
    }.toSet().size

    private fun save(bitmap: Bitmap, name: String) {
        val dir = System.getenv("TEST_UNDECLARED_OUTPUTS_DIR") ?: return
        File(dir, name).outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun exactly(size: Int): Int = View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY)

    private companion object {
        const val WIDTH_DP = 411
        const val HEIGHT_DP = 1_000
        const val SAMPLE = 7

        val VARIANTS = mapOf(
            "en-light" to "en-w411dp-h891dp-notnight-xhdpi",
            "en-dark" to "en-w411dp-h891dp-night-xhdpi",
            "ru-light" to "ru-w411dp-h891dp-notnight-xhdpi",
            "ru-dark" to "ru-w411dp-h891dp-night-xhdpi",
        )
    }
}
