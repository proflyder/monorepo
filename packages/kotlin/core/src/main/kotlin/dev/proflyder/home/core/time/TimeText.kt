package dev.proflyder.home.core.time

import java.time.DateTimeException
import java.time.ZoneId

object TimeText {
    sealed interface ParseResult<out T> {
        data class Valid<T>(val value: T) : ParseResult<T>
        data class Invalid(val reason: TimeProblem) : ParseResult<Nothing>
    }

    enum class TimeProblem {
        EMPTY,
        UNKNOWN_TIMEZONE,
    }

    fun parseZone(raw: String): ParseResult<ZoneId> {
        val text = raw.trim()
        if (text.isEmpty()) return ParseResult.Invalid(TimeProblem.EMPTY)
        if (text.contains(' ') || text.any { it.isISOControl() }) {
            return ParseResult.Invalid(TimeProblem.UNKNOWN_TIMEZONE)
        }
        return try {
            ParseResult.Valid(ZoneId.of(text))
        } catch (_: DateTimeException) {
            ParseResult.Invalid(TimeProblem.UNKNOWN_TIMEZONE)
        }
    }
}

object Weekdays {
    fun isValid(days: Iterable<Int>): Boolean {
        val list = days.toList()
        return list.isNotEmpty() && list.all { it in 1..7 } && list.distinct().size == list.size
    }
}
