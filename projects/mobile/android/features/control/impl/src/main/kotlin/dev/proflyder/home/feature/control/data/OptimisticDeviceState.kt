package dev.proflyder.home.feature.control.data

import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.LightAdjust
import dev.proflyder.home.core.model.LightControls
import dev.proflyder.home.core.model.PowerState
import dev.proflyder.home.core.model.VolumeControls
import kotlin.math.abs
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

internal data class Expectation(
    val power: PowerState? = null,
    val volume: VolumeControls? = null,
    val adjust: LightAdjust? = null,
) {
    fun satisfiedBy(entry: ControlEntry): Boolean =
        (power == null || entry.power == power) && (volume == null || entry.volume == volume) &&
            (adjust == null || entry.light?.shows(adjust) != false)

    fun reportedBy(entry: ControlEntry): Boolean =
        (power == null || entry.power != null) && (volume == null || entry.volume != null)

    fun applyTo(entry: ControlEntry): ControlEntry {
        val adjusted = adjust?.let(entry::withAdjust) ?: entry
        return adjusted.copy(power = power ?: adjusted.power, volume = volume ?: adjusted.volume)
    }
}

internal const val LIGHT_MODE_COLOR = "color"
private const val PERCENT_TOLERANCE = 2
private const val KELVIN_TOLERANCE = 100
private const val HUE_TOLERANCE = 3
private const val FULL_CIRCLE = 360

private fun LightControls.shows(adjust: LightAdjust): Boolean =
    near(adjust.brightnessPct, brightnessPct, PERCENT_TOLERANCE) &&
        near(adjust.kelvin, kelvin, KELVIN_TOLERANCE) &&
        near(adjust.saturation, saturation, PERCENT_TOLERANCE) &&
        (adjust.saturation == 0 || nearHue(adjust.hue, hue))

private fun near(expected: Int?, actual: Int, tolerance: Int): Boolean =
    expected == null || abs(expected - actual) <= tolerance

private fun nearHue(expected: Int?, actual: Int): Boolean {
    expected ?: return true
    val distance = abs(expected - actual) % FULL_CIRCLE
    return minOf(distance, FULL_CIRCLE - distance) <= HUE_TOLERANCE
}

internal data class TimedExpectation(val expectation: Expectation, val deadlineNanos: Long, val before: ControlEntry?) {
    fun ignoredBy(entry: ControlEntry): Boolean =
        !expectation.satisfiedBy(entry) && expectation.reportedBy(entry) && before?.sameState(entry) != false

    private fun ControlEntry.sameState(other: ControlEntry): Boolean =
        power == other.power && light == other.light && volume == other.volume
}

internal class OptimisticDeviceState(private val clock: Clock, private val ttlNanos: Long) {
    private val pending = MutableStateFlow<Map<String, TimedExpectation>>(emptyMap())

    val expectations: StateFlow<Map<String, TimedExpectation>> = pending.asStateFlow()

    @Volatile private var seen: Map<String, ControlEntry> = emptyMap()

    fun expect(entryId: String, expectation: Expectation) = pending.update {
        it + (entryId to TimedExpectation(expectation, clock.elapsedNanos() + ttlNanos, seen[entryId]))
    }

    fun drop(entryId: String) = pending.update { it - entryId }

    fun isPending(entryId: String): Boolean = entryId in pending.value

    fun settle(entries: List<ControlEntry>): List<ControlEntry> {
        val byId = entries.associateBy { it.id }
        seen = byId
        val now = clock.elapsedNanos()
        val silent = pending.value.filterValues { it.deadlineNanos <= now }
            .mapNotNull { (id, timed) -> byId[id]?.takeIf(timed::ignoredBy) }
        pending.update { current -> current.filter { (id, timed) -> timed.stillExpected(byId[id], now) } }
        return silent
    }

    fun overlay(entries: List<ControlEntry>, current: Map<String, TimedExpectation>): List<ControlEntry> {
        if (current.isEmpty()) return entries
        val now = clock.elapsedNanos()
        return entries.map { entry -> current[entry.id]?.takeIf { it.deadlineNanos > now }?.expectation?.applyTo(entry) ?: entry }
    }

    private fun TimedExpectation.stillExpected(entry: ControlEntry?, now: Long): Boolean =
        deadlineNanos > now && (entry == null || !expectation.satisfiedBy(entry))
}

internal fun ControlEntry.withAdjust(adjust: LightAdjust): ControlEntry {
    val current = light ?: return this
    return copy(
        power = PowerState.ON,
        light = current.copy(
            brightnessPct = adjust.brightnessPct ?: current.brightnessPct,
            kelvin = adjust.kelvin ?: current.kelvin,
            hue = adjust.hue ?: current.hue,
            saturation = adjust.saturation ?: current.saturation,
            mode = adjust.modeAfter(current.mode),
        ),
    )
}

private fun LightAdjust.modeAfter(current: String): String = when {
    hue != null || saturation != null -> LIGHT_MODE_COLOR
    kelvin != null -> ""
    else -> current
}
