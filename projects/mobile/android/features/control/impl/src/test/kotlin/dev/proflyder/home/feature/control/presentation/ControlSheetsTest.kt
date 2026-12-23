package dev.proflyder.home.feature.control.presentation

import android.os.Looper
import android.view.KeyEvent
import android.view.View
import android.widget.TextView
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.slider.Slider
import dev.proflyder.home.core.designsystem.R as DesignR
import dev.proflyder.home.core.model.ControlAction
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.ControlKind
import dev.proflyder.home.core.model.LightControls
import dev.proflyder.home.core.model.VolumeControls
import dev.proflyder.home.feature.control.impl.R
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
internal class ControlSheetsTest {
    private val context = ContextThemeWrapper(RuntimeEnvironment.getApplication(), DesignR.style.Base_Theme_Home)
    private val levels = mutableListOf<Int>()
    private val mutes = mutableListOf<Boolean>()
    private val station = ControlEntry(
        id = "volume.station",
        kind = ControlKind.VOLUME,
        title = "Station",
        room = "",
        icon = "",
        actions = setOf(ControlAction.SET, ControlAction.MUTE),
        power = null,
        available = true,
        volume = VolumeControls(level = 20),
    )

    private fun volumeSheet() =
        VolumeSheet(context, station, null, onLevel = { _, level -> levels += level }, onMuted = { _, muted -> mutes += muted })

    private fun station(volume: VolumeControls) = listOf(station.copy(volume = volume))

    @Test
    fun muteFollowsTheCatalogAndNotTheTap() {
        val sheet = volumeSheet()
        val value = sheet.content.findViewById<TextView>(R.id.volume_main_value)
        sheet.content.findViewById<View>(R.id.volume_mute).performClick()
        assertEquals(listOf(true), mutes)
        assertEquals("20%", value.text.toString())
        sheet.render(station(VolumeControls(level = 20, muted = true)))
        assertEquals(context.getString(R.string.control_volume_muted), value.text.toString())
        sheet.render(station(VolumeControls(level = 20)))
        assertEquals("20%", value.text.toString())
    }

    @Test
    fun aHeldVolumeKeySendsOneLevel() {
        val sheet = volumeSheet()
        repeat(4) { sheet.onHardwareKey(KeyEvent.KEYCODE_VOLUME_UP, KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_VOLUME_UP)) }
        sheet.render(station(VolumeControls(level = 20)))
        assertEquals(40f, sheet.content.findViewById<Slider>(R.id.volume_main_slider).value)
        assertEquals(emptyList<Int>(), levels)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        assertEquals(listOf(40), levels)
    }

    @Test
    fun theLightSheetFollowsTheCatalog() {
        val controls = LightControls(brightness = true, colorTemp = false, color = false, brightnessPct = 30)
        val lamp = station.copy(id = "light.lamp", kind = ControlKind.LIGHT, volume = null, light = controls)
        val sheet = LightSheet(context, lamp) { }
        sheet.render(listOf(lamp.copy(light = controls.copy(brightnessPct = 80))))
        assertEquals(80f, sheet.content.findViewById<Slider>(R.id.light_brightness).value)
    }
}
