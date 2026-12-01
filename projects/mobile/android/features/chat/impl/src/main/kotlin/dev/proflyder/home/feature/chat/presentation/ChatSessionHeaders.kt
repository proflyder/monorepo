package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.ChatHeaderAction
import dev.proflyder.home.core.model.ChatHeaderKind
import dev.proflyder.home.core.model.ChatSessionHeader
import dev.proflyder.home.core.model.ChatStatusCount
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId

internal sealed interface RunMoment {
    val time: LocalTime

    data class Today(override val time: LocalTime) : RunMoment

    data class Tomorrow(override val time: LocalTime) : RunMoment

    data class Later(val date: LocalDate, override val time: LocalTime) : RunMoment
}

internal sealed interface HeaderState {
    data object Idle : HeaderState

    data object Running : HeaderState

    data class Failed(val error: String) : HeaderState
}

internal data class SessionHeaderView(
    val kind: ChatHeaderKind,
    val title: String,
    val nextRun: RunMoment?,
    val state: HeaderState,
    val counts: List<ChatStatusCount>,
    val action: ChatHeaderAction?,
    val requested: Boolean = false,
) {
    val actionEnabled: Boolean get() = !requested && state != HeaderState.Running
}

internal object SessionHeaders {
    fun view(header: ChatSessionHeader, now: Long, zone: ZoneId, requested: Boolean): SessionHeaderView = SessionHeaderView(
        kind = header.kind,
        title = header.title,
        nextRun = header.nextRunMillis?.let { runMoment(it, now, zone) },
        state = stateOf(header),
        counts = header.counts,
        action = header.actions.firstOrNull(),
        requested = requested,
    )

    fun runMoment(millis: Long, now: Long, zone: ZoneId): RunMoment {
        val at = Instant.ofEpochMilli(millis).atZone(zone)
        val today = Instant.ofEpochMilli(now).atZone(zone).toLocalDate()
        val time = at.toLocalTime().withSecond(0).withNano(0)
        return when (at.toLocalDate()) {
            today -> RunMoment.Today(time)
            today.plusDays(1) -> RunMoment.Tomorrow(time)
            else -> RunMoment.Later(at.toLocalDate(), time)
        }
    }

    private fun stateOf(header: ChatSessionHeader): HeaderState = when {
        header.running -> HeaderState.Running
        header.lastError != null -> HeaderState.Failed(header.lastError.orEmpty())
        else -> HeaderState.Idle
    }
}
