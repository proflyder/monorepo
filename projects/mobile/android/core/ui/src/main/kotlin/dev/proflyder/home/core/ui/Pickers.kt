package dev.proflyder.home.core.ui

import androidx.fragment.app.FragmentManager
import com.google.android.material.datepicker.CalendarConstraints
import com.google.android.material.datepicker.DateValidatorPointForward
import com.google.android.material.datepicker.MaterialDatePicker
import com.google.android.material.timepicker.MaterialTimePicker
import com.google.android.material.timepicker.TimeFormat
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset

class TimePickerHost(
    private val manager: FragmentManager,
    private val tag: String,
    private val onPicked: (hour: Int, minute: Int) -> Unit,
) {
    init {
        (manager.findFragmentByTag(tag) as? MaterialTimePicker)?.let(::listen)
    }

    fun show(hour: Int, minute: Int) = timePicker(hour, minute).also(::listen).show(manager, tag)

    private fun listen(picker: MaterialTimePicker) {
        picker.addOnPositiveButtonClickListener { onPicked(picker.hour, picker.minute) }
    }
}

class DatePickerHost(
    private val manager: FragmentManager,
    private val tag: String,
    private val onPicked: (LocalDate) -> Unit,
) {
    init {
        restored()?.let(::listen)
    }

    fun show(selected: LocalDate, notBefore: LocalDate) = datePicker(selected, notBefore).also(::listen).show(manager, tag)

    @Suppress("UNCHECKED_CAST")
    private fun restored(): MaterialDatePicker<Long>? = manager.findFragmentByTag(tag) as? MaterialDatePicker<Long>

    private fun listen(picker: MaterialDatePicker<Long>) {
        picker.addOnPositiveButtonClickListener { onPicked(it.toUtcDate()) }
    }
}

fun FragmentManager.showTimePicker(hour: Int, minute: Int, onPicked: (hour: Int, minute: Int) -> Unit) =
    TimePickerHost(this, "time_picker", onPicked).show(hour, minute)

fun FragmentManager.showDatePicker(selected: LocalDate, notBefore: LocalDate, onPicked: (LocalDate) -> Unit) =
    DatePickerHost(this, "date_picker", onPicked).show(selected, notBefore)

private fun timePicker(hour: Int, minute: Int): MaterialTimePicker = MaterialTimePicker.Builder()
    .setTimeFormat(TimeFormat.CLOCK_24H)
    .setHour(hour)
    .setMinute(minute)
    .build()

private fun datePicker(selected: LocalDate, notBefore: LocalDate): MaterialDatePicker<Long> =
    MaterialDatePicker.Builder.datePicker()
        .setSelection(selected.toUtcMillis())
        .setCalendarConstraints(
            CalendarConstraints.Builder()
                .setStart(notBefore.toUtcMillis())
                .setValidator(DateValidatorPointForward.from(notBefore.toUtcMillis()))
                .build(),
        )
        .build()

private fun LocalDate.toUtcMillis(): Long = atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()

private fun Long.toUtcDate(): LocalDate = Instant.ofEpochMilli(this).atZone(ZoneOffset.UTC).toLocalDate()
