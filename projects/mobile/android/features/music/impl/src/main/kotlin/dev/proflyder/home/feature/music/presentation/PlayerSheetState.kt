package dev.proflyder.home.feature.music.presentation

import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

@SingleIn(AppScope::class)
@Inject
internal class PlayerSheetState {
    private val current = MutableStateFlow(PlayerSheet.COLLAPSED)

    val sheet: StateFlow<PlayerSheet> = current.asStateFlow()

    fun show(sheet: PlayerSheet) {
        current.value = sheet
    }
}
