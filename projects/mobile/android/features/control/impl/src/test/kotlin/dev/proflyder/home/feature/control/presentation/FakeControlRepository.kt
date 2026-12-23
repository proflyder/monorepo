package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.ControlAction
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.LightAdjust
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.feature.control.ControlCatalogState
import dev.proflyder.home.feature.control.ControlRepository
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow

internal class FakeControlRepository : ControlRepository {
    val calls = mutableListOf<String>()
    var result: Outcome<Unit> = Outcome.Success(Unit)

    override val catalog = MutableStateFlow(ControlCatalogState())
    override val unanswered = MutableSharedFlow<ControlEntry>()

    override fun refresh() = Unit

    override suspend fun send(entryId: String, action: ControlAction): Outcome<Unit> = record("$entryId $action")

    override suspend fun adjust(entryId: String, adjust: LightAdjust): Outcome<Unit> = record("$entryId adjust")

    override suspend fun speak(entryId: String, text: String): Outcome<Unit> = record("$entryId speak $text")

    override suspend fun setVolume(entryId: String, level: Int): Outcome<Unit> = record("$entryId volume $level")

    override suspend fun setVolumeMuted(entryId: String, muted: Boolean): Outcome<Unit> = record("$entryId muted $muted")

    private fun record(call: String): Outcome<Unit> = result.also { calls += call }
}
