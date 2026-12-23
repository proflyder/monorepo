package dev.proflyder.home.feature.music

import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.MotionPacket
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.core.network.MotionClient
import dev.proflyder.home.core.network.PlayerClient
import kotlin.time.Duration
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow

internal object MusicFakes {
    val playing = StationPlayer(
        configured = true,
        status = PlaybackStatus.PLAYING,
        title = "Midnight City",
        artist = "M83",
        album = "Hurry Up, We're Dreaming",
        artwork = "a1",
        durationMs = 243_000,
        positionMs = 62_000,
        volume = 35,
        actions = PlayerAction.entries.toSet(),
    )

    val paused = playing.copy(status = PlaybackStatus.PAUSED)

    val idle = StationPlayer(configured = true, status = PlaybackStatus.IDLE)

    fun artworkBytes(): ByteArray =
        checkNotNull(javaClass.getResourceAsStream("/fixtures/artwork.png")).use { it.readBytes() }
}

internal class FakePlayerClient(var next: Outcome<StationPlayer> = Outcome.Success(MusicFakes.playing)) : PlayerClient {
    val sent = mutableListOf<PlayerCommand>()
    var loads = 0
    var latency: Duration = Duration.ZERO
    var sendResult: Outcome<Unit> = Outcome.Success(Unit)

    override suspend fun state(): Outcome<StationPlayer> {
        loads += 1
        val answer = next
        delay(latency)
        return answer
    }

    override suspend fun send(command: PlayerCommand): Outcome<Unit> {
        sent += command
        return sendResult
    }

    override suspend fun artwork(version: String): Outcome<ByteArray> = Outcome.Success(byteArrayOf(1))
}

internal class FakeClock(var nanos: Long = 0) : Clock {
    override fun wallMillis(): Long = nanos / 1_000_000

    override fun elapsedNanos(): Long = nanos
}

internal class FakeMotionClient(
    private val packets: List<MotionPacket>,
    private val failure: Throwable? = null,
) : MotionClient {
    var opened = 0

    override fun packets(): Flow<MotionPacket> = flow {
        opened += 1
        packets.forEach { emit(it) }
        failure?.let { throw it }
    }
}
