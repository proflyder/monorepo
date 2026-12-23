package dev.proflyder.home.feature.control.presentation

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.drawable.GradientDrawable
import android.view.LayoutInflater
import android.view.View
import com.google.android.material.bottomsheet.BottomSheetDialog
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.LightAdjust
import dev.proflyder.home.core.model.LightControls
import dev.proflyder.home.core.model.LightRanges
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.control.LightColors
import dev.proflyder.home.feature.control.data.LIGHT_MODE_COLOR
import dev.proflyder.home.feature.control.impl.R
import dev.proflyder.home.feature.control.impl.databinding.SheetLightBinding
import kotlin.math.roundToInt

internal class LightSheet(
    context: Context,
    private val entry: ControlEntry,
    private val onAdjust: (LightAdjust) -> Unit,
) {
    private val dialog = BottomSheetDialog(context)
    private val views = SheetLightBinding.inflate(LayoutInflater.from(context))
    private val touch = SheetTouch()
    private var light = requireNotNull(entry.light)
    private val ranges = LightRanges.of(light)

    private var temperature = 0
    private var hue = 0
    private var saturation = 0
    private var colorMode = false
    private var brightnessKnown = false
    private var temperatureKnown = false

    init {
        dialog.setContentView(views.root)
        views.lightTitle.text = entry.localizedTitle(views.root.context)
        setupBrightness()
        setupTemperature()
        setupColor()
        show(light)
    }

    fun show() = dialog.show()

    fun dismiss() = dialog.dismiss()

    internal val content: View get() = views.root

    fun render(entries: List<ControlEntry>) {
        val fresh = entries.firstOrNull { it.id == entry.id }?.light ?: return
        if (!touch.active && fresh != light) show(fresh)
    }

    private fun show(fresh: LightControls) {
        light = fresh
        colorMode = fresh.color && (fresh.mode == LIGHT_MODE_COLOR || (fresh.mode.isEmpty() && !fresh.colorTemp))
        showBrightness()
        showTemperature()
        showColor()
        renderPreview()
    }

    private fun setupBrightness() {
        val range = ranges.brightness
        views.lightBrightnessGroup.setVisible(range != null)
        if (range == null) return
        views.lightBrightness.valueFrom = range.first.toFloat()
        views.lightBrightness.valueTo = range.last.toFloat()
        views.lightBrightness.value = range.last.toFloat()
        views.lightBrightness.addOnChangeListener { _, value, fromUser ->
            if (fromUser) brightnessKnown = true
            showPercent(value)
        }
        touch.bind(views.lightBrightness) { onAdjust(LightAdjust(brightnessPct = it.roundToInt())) }
    }

    private fun showBrightness() {
        val range = ranges.brightness ?: return
        brightnessKnown = light.brightnessPct > 0
        val shown = ranges.brightnessOf(light.brightnessPct.takeIf { brightnessKnown }, LightRanges.MAX_BRIGHTNESS) ?: range.last
        views.lightBrightness.value = shown.toFloat()
        showPercent(shown.toFloat())
    }

    private fun showPercent(value: Float) {
        views.lightBrightnessValue.text =
            if (brightnessKnown) views.root.context.getString(R.string.control_light_percent, value.roundToInt()) else UNKNOWN
    }

    private fun setupTemperature() {
        val range = ranges.kelvin
        views.lightTempGroup.setVisible(range != null)
        if (range == null) return
        views.lightTemp.valueFrom = range.first.toFloat()
        views.lightTemp.valueTo = range.last.toFloat()
        views.lightTemp.value = range.first.toFloat()
        views.lightTemp.setTrackGradient(intArrayOf(LightColors.kelvinToArgb(range.first), LightColors.kelvinToArgb(range.last)))
        views.lightTemp.addOnChangeListener { _, value, fromUser ->
            onTemperatureChanged(value, fromUser)
        }
        touch.bind(views.lightTemp) { onAdjust(LightAdjust(kelvin = it.roundToInt())) }
    }

    private fun showTemperature() {
        val range = ranges.kelvin
        temperatureKnown = light.kelvin > 0
        temperature = range?.let { ranges.kelvinOf(light.kelvin, 0) ?: it.first } ?: light.kelvin
        if (range == null) return
        views.lightTemp.value = temperature.toFloat()
        showKelvin()
    }

    private fun onTemperatureChanged(value: Float, fromUser: Boolean) {
        temperature = value.roundToInt()
        if (fromUser) {
            colorMode = false
            temperatureKnown = true
        }
        showKelvin()
        renderPreview()
    }

    private fun showKelvin() {
        views.lightTempValue.text =
            if (temperatureKnown) views.root.context.getString(R.string.control_light_kelvin, temperature) else UNKNOWN
    }

    private fun setupColor() {
        views.lightColorGroup.setVisible(light.color)
        if (!light.color) return
        views.lightHue.setTrackGradient(IntArray(HUE_STOPS) { LightColors.hsToArgb(it * HUE_STEP, FULL) })
        views.lightHue.addOnChangeListener { _, value, fromUser ->
            hue = value.roundToInt()
            if (fromUser) colorMode = true
            renderPreview()
        }
        views.lightSaturation.addOnChangeListener { _, value, fromUser ->
            onSaturationChanged(value, fromUser)
        }
        val sendColor: (Float) -> Unit = { onAdjust(LightAdjust(hue = hue, saturation = saturation)) }
        touch.bind(views.lightHue, sendColor)
        touch.bind(views.lightSaturation, sendColor)
    }

    private fun showColor() {
        hue = light.hue
        saturation = light.saturation
        if (!light.color) return
        views.lightHue.value = light.hue.coerceIn(0, MAX_HUE).toFloat()
        views.lightSaturation.value = light.saturation.coerceIn(0, FULL).toFloat()
        showSaturation()
    }

    private fun onSaturationChanged(value: Float, fromUser: Boolean) {
        saturation = value.roundToInt()
        if (fromUser) colorMode = true
        showSaturation()
        renderPreview()
    }

    private fun showSaturation() {
        views.lightSaturationValue.text = views.root.context.getString(R.string.control_light_percent, saturation)
    }

    private fun renderPreview() {
        val argb = when {
            colorMode && light.color -> LightColors.hsToArgb(hue, saturation)
            light.colorTemp && temperatureKnown -> LightColors.kelvinToArgb(temperature)
            else -> LightColors.kelvinToArgb(NEUTRAL_KELVIN)
        }
        (views.lightPreview.background.mutate() as GradientDrawable).setColor(ColorStateList.valueOf(argb))
    }

    private companion object {
        const val NEUTRAL_KELVIN = 4000
        const val UNKNOWN = "—"
        const val HUE_STOPS = 7
        const val HUE_STEP = 60
        const val MAX_HUE = 360
        const val FULL = 100
    }
}
