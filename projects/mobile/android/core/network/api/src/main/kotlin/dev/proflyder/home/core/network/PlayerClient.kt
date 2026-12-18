package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer

interface PlayerClient {
    suspend fun state(): Outcome<StationPlayer>

    suspend fun send(command: PlayerCommand): Outcome<Unit>

    suspend fun artwork(version: String): Outcome<ByteArray>
}
