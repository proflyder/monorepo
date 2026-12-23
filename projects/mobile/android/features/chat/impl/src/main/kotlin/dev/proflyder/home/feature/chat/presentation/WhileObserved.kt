package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.feature.chat.data.LIVE_STOP_MILLIS
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingCommand
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.launchIn

@OptIn(ExperimentalCoroutinesApi::class)
internal fun CoroutineScope.whileObserved(subscribers: StateFlow<Int>, source: () -> Flow<Unit>) {
    SharingStarted.WhileSubscribed(LIVE_STOP_MILLIS).command(subscribers)
        .distinctUntilChanged()
        .flatMapLatest { command -> if (command == SharingCommand.START) source() else emptyFlow() }
        .launchIn(this)
}
