package dev.proflyder.home

import android.os.Looper
import android.view.View
import android.widget.TextView
import com.google.android.material.timepicker.MaterialTimePicker
import dev.proflyder.home.feature.alarms.impl.R as AlarmsR
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AlarmPickerRecreationTest {
    private val controller = Robolectric.buildActivity(MainActivity::class.java).setup()

    @Test
    fun aTimePickedAfterRecreationReachesTheAlarmEditor() {
        idle()
        controller.get().router.selectTab("alarms")
        click(AlarmsR.id.alarms_add)
        click(AlarmsR.id.alarm_editor_time)
        controller.recreate()
        idle()
        confirm(hour = 5, minute = 7)
        assertEquals("05:07", controller.get().findViewById<TextView>(AlarmsR.id.alarm_editor_time).text.toString())
    }

    private fun confirm(hour: Int, minute: Int) {
        val editor = controller.get().supportFragmentManager.findFragmentById(R.id.fragment_container)
        val picker = editor?.childFragmentManager?.fragments?.filterIsInstance<MaterialTimePicker>()?.single() ?: error("no picker")
        picker.hour = hour
        picker.minute = minute
        picker.requireDialog().findViewById<View>(com.google.android.material.R.id.material_timepicker_ok_button).performClick()
        idle()
    }

    private fun click(id: Int) {
        idle()
        controller.get().findViewById<View>(id).performClick()
        idle()
    }

    private fun idle() {
        shadowOf(Looper.getMainLooper()).idle()
        controller.get().supportFragmentManager.executePendingTransactions()
        shadowOf(Looper.getMainLooper()).idle()
    }
}
