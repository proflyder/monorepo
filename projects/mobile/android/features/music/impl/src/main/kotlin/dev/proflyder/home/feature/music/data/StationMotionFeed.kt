package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.MotionPacket
import dev.proflyder.home.core.network.MotionClient
import dev.proflyder.home.core.runtime.Backoff
import dev.proflyder.home.core.runtime.reconnecting
import java.io.IOException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flatMapLatest

@OptIn(ExperimentalCoroutinesApi::class)
internal class StationMotionFeed(
    private val client: MotionClient,
    private val backoff: Backoff = Backoff(),
) {
    fun packets(wanted: Flow<Boolean>): Flow<MotionPacket> = wanted
        .distinctUntilChanged()
        .flatMapLatest(::streamWhen)

    private fun streamWhen(wanted: Boolean): Flow<MotionPacket> = when {
        wanted -> client.packets().reconnecting(backoff) { it is IOException }
        else -> emptyFlow()
    }
}
