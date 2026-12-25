package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.presentation.ScreenVisibility
import dev.proflyder.home.core.runtime.tickerFlow
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach

@OptIn(ExperimentalCoroutinesApi::class)
internal fun CoroutineScope.whileVisible(visibility: ScreenVisibility, period: Duration, block: suspend () -> Unit) {
    visibility.visible
        .flatMapLatest { isVisible -> if (isVisible) tickerFlow(period) else emptyFlow() }
        .onEach { block() }
        .launchIn(this)
}

internal val READ_PERIOD = 15.seconds

internal val CLOCK_PERIOD = 5.seconds
