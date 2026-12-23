package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.core.model.ServerClock
import dev.proflyder.home.core.model.Timer
import dev.proflyder.home.core.model.TimerState
import dev.proflyder.home.core.runtime.tickerFlow
import dev.proflyder.home.feature.control.HubCard
import dev.proflyder.home.feature.control.HubCards
import dev.proflyder.home.feature.control.HubFormat
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map

internal class HubViews(private val clock: ServerClock) {
    @OptIn(ExperimentalCoroutinesApi::class)
    fun of(timers: Flow<List<Timer>>, reminders: Flow<List<Schedule>>, visible: Flow<Boolean>): Flow<HubView> =
        combine(timers, reminders, visible, ::Triple).flatMapLatest { (running, planned, shown) ->
            if (shown) ticking(running, planned) else flowOf(view(running, planned, clock.nowUnix()))
        }

    private fun ticking(timers: List<Timer>, reminders: List<Schedule>): Flow<HubView> {
        val counting = timers.any { it.state == TimerState.RUNNING }
        return tickerFlow(if (counting) COUNTDOWN_TICK else IDLE_TICK).map { view(timers, reminders, clock.nowUnix()) }
    }

    private fun view(timers: List<Timer>, reminders: List<Schedule>, now: Long): HubView {
        val cards = HubCards.build(timers, reminders, now)
        val remaining = cards.filterIsInstance<HubCard.TimerCard>()
            .associate { it.key to HubFormat.timerRemaining(it.timer, now) }
        return HubView(cards, remaining, now)
    }

    private companion object {
        val COUNTDOWN_TICK = 1.seconds
        val IDLE_TICK = 1.minutes
    }
}
