package dev.proflyder.home.core.ui

import android.os.Bundle
import android.os.Looper
import android.view.View
import androidx.fragment.app.DialogFragment
import androidx.fragment.app.Fragment
import androidx.fragment.app.FragmentActivity
import java.time.LocalDate
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PickerHostTest {
    class PickingFragment : Fragment() {
        val picked = mutableListOf<Any>()
        lateinit var time: TimePickerHost
        lateinit var date: DatePickerHost

        override fun onCreate(savedInstanceState: Bundle?) {
            super.onCreate(savedInstanceState)
            time = TimePickerHost(childFragmentManager, "time") { hour, minute -> picked += hour to minute }
            date = DatePickerHost(childFragmentManager, "date") { picked += it }
        }
    }

    class HostActivity : FragmentActivity() {
        override fun onCreate(savedInstanceState: Bundle?) {
            setTheme(com.google.android.material.R.style.Theme_Material3_DayNight)
            super.onCreate(savedInstanceState)
        }
    }

    private val controller = Robolectric.buildActivity(HostActivity::class.java).setup()

    private fun fragment(): PickingFragment =
        controller.get().supportFragmentManager.findFragmentByTag(HOST) as PickingFragment

    private fun recreateWith(open: PickingFragment.() -> Unit) {
        controller.get().supportFragmentManager.beginTransaction().add(PickingFragment(), HOST).commitNow()
        fragment().open()
        idle()
        controller.recreate()
        idle()
    }

    private fun confirm(tag: String, button: Int) {
        val picker = fragment().childFragmentManager.findFragmentByTag(tag) as DialogFragment
        picker.requireDialog().findViewById<View>(button).performClick()
        idle()
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    @Test
    fun aTimePickedAfterRecreationReachesTheNewScreen() {
        recreateWith { time.show(7, 45) }
        confirm("time", com.google.android.material.R.id.material_timepicker_ok_button)
        assertEquals(listOf<Any>(7 to 45), fragment().picked)
    }

    @Test
    fun aDatePickedAfterRecreationReachesTheNewScreen() {
        val day = LocalDate.of(2026, 12, 24)
        recreateWith { date.show(day, day.minusDays(1)) }
        confirm("date", com.google.android.material.R.id.confirm_button)
        assertEquals(listOf<Any>(day), fragment().picked)
    }

    private companion object {
        const val HOST = "host"
    }
}
