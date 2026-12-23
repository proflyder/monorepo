package dev.proflyder.home.feature.scenarios.presentation.dialog

import android.content.Context
import android.view.LayoutInflater
import android.view.View
import dev.proflyder.home.feature.scenarios.impl.R
import dev.proflyder.home.feature.scenarios.impl.databinding.DialogScenarioVolumeBinding
import dev.proflyder.home.feature.scenarios.presentation.editor.VolumeForm
import kotlin.math.roundToInt

internal class VolumeFormDialog : ScenarioFormDialog<VolumeForm>(VolumeForm::class) {
    private lateinit var editor: VolumeLevelEditor

    override val titleRes: Int = R.string.scenarios_volume_dialog_title

    override fun createContent(): View {
        editor = VolumeLevelEditor(requireContext()) { level -> edit { it.copy(level = level) } }
        return editor.root
    }

    override fun render(value: VolumeForm) = editor.render(value.level)
}

internal class VolumeLevelEditor(context: Context, onLevel: (Int) -> Unit) {
    private val views = DialogScenarioVolumeBinding.inflate(LayoutInflater.from(context))

    val root: View get() = views.root

    init {
        views.volumeSlider.addOnChangeListener { _, value, fromUser -> if (fromUser) onLevel(value.roundToInt()) }
    }

    fun render(level: Int) {
        views.volumeSlider.value = level.toFloat()
        views.volumeValue.text = root.context.getString(R.string.scenarios_volume_percent, level)
    }
}
