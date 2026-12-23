package dev.proflyder.home.feature.control.presentation

import android.content.Context
import android.view.KeyEvent
import android.view.LayoutInflater
import android.view.View
import com.google.android.material.bottomsheet.BottomSheetDialog
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.control.impl.R
import dev.proflyder.home.feature.control.impl.databinding.SheetVolumeBinding
import kotlin.math.roundToInt

internal class VolumeSheet(
    context: Context,
    private var entry: ControlEntry,
    private var announceEntry: ControlEntry?,
    private val onLevel: (ControlEntry, Int) -> Unit,
    private val onMuted: (ControlEntry, Boolean) -> Unit,
) {
    private val dialog = BottomSheetDialog(context)
    private val views = SheetVolumeBinding.inflate(LayoutInflater.from(context))
    private val touch = SheetTouch()
    private val keys = DelayedSend { onLevel(entry, level) }
    private var level = 0

    private val muted: Boolean get() = entry.volume?.muted ?: false

    init {
        dialog.setContentView(views.root)
        views.volumeTitle.text = views.root.context.getString(R.string.control_volume_title)
        setupMain()
        setupAnnounce()
        dialog.setOnKeyListener { _, keyCode, event -> onHardwareKey(keyCode, event) }
        dialog.setOnDismissListener { keys.flush() }
        show(entry, announceEntry)
    }

    internal val content: View get() = views.root

    fun show() = dialog.show()

    fun dismiss() = dialog.dismiss()

    fun render(entries: List<ControlEntry>) {
        if (touch.active || keys.waiting) return
        val fresh = entries.firstOrNull { it.id == entry.id } ?: return
        show(fresh, announceEntry?.let { old -> entries.firstOrNull { it.id == old.id } ?: old })
    }

    private fun show(main: ControlEntry, announce: ControlEntry?) {
        entry = main
        announceEntry = announce
        level = snap(main.volume?.level ?: 0)
        views.volumeMainSlider.value = level.toFloat()
        views.volumeAnnounceSlider.value = snap(announce?.volume?.level ?: 0).toFloat()
        showMute()
        showMainValue()
        showAnnouncePercent(views.volumeAnnounceSlider.value)
    }

    private fun setupMain() {
        views.volumeMainSlider.addOnChangeListener { _, value, fromUser ->
            if (fromUser) showMainPercent(value)
        }
        touch.bind(views.volumeMainSlider) { onLevel(entry, it.roundToInt()) }
        views.volumeMute.setOnClickListener { onMuted(entry, !muted) }
    }

    private fun setupAnnounce() {
        views.volumeAnnounceGroup.setVisible(announceEntry != null)
        views.volumeAnnounceSlider.addOnChangeListener { _, value, _ -> showAnnouncePercent(value) }
        touch.bind(views.volumeAnnounceSlider) { value -> announceEntry?.let { onLevel(it, value.roundToInt()) } }
    }

    private fun showMute() {
        views.volumeMute.setImageResource(if (muted) R.drawable.control_ic_volume_off else R.drawable.control_ic_volume_up)
        views.volumeMute.contentDescription = views.root.context.getString(
            if (muted) R.string.control_volume_unmute else R.string.control_volume_mute,
        )
    }

    private fun showMainValue() {
        views.volumeMainValue.text =
            if (muted) views.root.context.getString(R.string.control_volume_muted) else percent(level)
    }

    private fun showMainPercent(value: Float) {
        level = value.roundToInt()
        views.volumeMainValue.text = percent(level)
    }

    private fun showAnnouncePercent(value: Float) {
        views.volumeAnnounceValue.text = percent(value.roundToInt())
    }

    private fun percent(value: Int): String =
        views.root.context.getString(R.string.control_volume_percent, value)

    internal fun onHardwareKey(keyCode: Int, event: KeyEvent): Boolean {
        val step = when (keyCode) {
            KeyEvent.KEYCODE_VOLUME_UP -> STEP
            KeyEvent.KEYCODE_VOLUME_DOWN -> -STEP
            else -> return false
        }
        if (event.action != KeyEvent.ACTION_DOWN) return true
        applyHardwareStep(step)
        return true
    }

    private fun applyHardwareStep(step: Int) {
        level = (level + step).coerceIn(0, MAX)
        views.volumeMainSlider.value = level.toFloat()
        showMainValue()
        keys.schedule()
    }

    private companion object {
        const val STEP = 5
        const val MAX = 100

        fun snap(value: Int): Int = (value / STEP.toDouble()).roundToInt().coerceIn(0, MAX / STEP) * STEP
    }
}
