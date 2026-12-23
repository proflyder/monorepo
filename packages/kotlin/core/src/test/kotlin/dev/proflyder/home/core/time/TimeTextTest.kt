package dev.proflyder.home.core.time

import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TimeTextTest {
    @Test
    fun validatesIanaTimezones() {
        val zone = TimeText.parseZone("Asia/Almaty")
        assertTrue(zone is TimeText.ParseResult.Valid)
        assertEquals(ZoneId.of("Asia/Almaty"), (zone as TimeText.ParseResult.Valid).value)

        assertEquals(
            TimeText.TimeProblem.UNKNOWN_TIMEZONE,
            (TimeText.parseZone("Mars/Olympus") as TimeText.ParseResult.Invalid).reason,
        )
        assertEquals(
            TimeText.TimeProblem.UNKNOWN_TIMEZONE,
            (TimeText.parseZone("Asia Almaty") as TimeText.ParseResult.Invalid).reason,
        )
    }

    @Test
    fun weekdaysAreUniqueIsoNumbers() {
        assertTrue(Weekdays.isValid(listOf(3, 1, 7)))
        listOf(emptyList(), listOf(0, 1), listOf(1, 8), listOf(2, 2)).forEach { assertFalse(Weekdays.isValid(it)) }
    }
}
