package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.core.network.PlayerClient
import dev.proflyder.home.core.runtime.Backoff
import dev.proflyder.home.core.runtime.tickerFlow
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import java.util.concurrent.atomic.AtomicInteger
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.FlowCollector
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.transformLatest
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

internal data class MusicPollPolicy(
    val foregroundActive: Duration = 1.seconds,
    val foregroundIdle: Duration = 5.seconds,
    val backgroundPlaying: Duration = 5.seconds,
    val backgroundPaused: Duration = 15.seconds,
    val settle: Duration = 400.milliseconds,
) {
    fun period(foreground: Boolean, activity: PlayerActivity): Duration? = when (activity) {
        PlayerActivity.PLAYING -> if (foreground) foregroundActive else backgroundPlaying
        PlayerActivity.PAUSED -> if (foreground) foregroundActive else backgroundPaused
        PlayerActivity.IDLE -> foregroundIdle.takeIf { foreground }
    }
}

internal enum class PlayerActivity {
    PLAYING,
    PAUSED,
    IDLE,
}

@OptIn(ExperimentalCoroutinesApi::class)
internal class PollingMusicPlayer(
    private val client: PlayerClient,
    foreground: Flow<Boolean>,
    allowed: Flow<Boolean>,
    private val clock: Clock,
    private val scope: CoroutineScope,
    private val policy: MusicPollPolicy = MusicPollPolicy(),
) : MusicPlayer {
    private val current = MutableStateFlow(PlayerState())
    private val commands = AtomicInteger()
    private val requests = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    override val state: StateFlow<PlayerState> = current.asStateFlow()

    override val artwork: StateFlow<Artwork?> = current
        .map { it.player?.artwork.orEmpty() }
        .distinctUntilChanged()
        .transformLatest { version -> loadArtwork(version) }
        .stateIn(scope, SharingStarted.Eagerly, null)

    init {
        val ticks = combine(foreground.distinctUntilChanged(), current.map(::activityOf).distinctUntilChanged()) { visible, activity ->
            policy.period(visible, activity)
        }.distinctUntilChanged().flatMapLatest(::ticksEvery)
        val polls = merge(ticks, requests).conflate()
        scope.launch { allowed.distinctUntilChanged().collectLatest { follow(polls, it) } }
    }

    private suspend fun follow(polls: Flow<Unit>, allowed: Boolean) {
        if (allowed) polls.collect { load() } else current.value = PlayerState()
    }

    override fun refresh() {
        requests.tryEmit(Unit)
    }

    override suspend fun send(command: PlayerCommand): Outcome<Unit> {
        commands.incrementAndGet()
        expect(command)
        val result = client.send(command)
        scope.launch { settleAfter(result) }
        return result
    }

    private suspend fun settleAfter(result: Outcome<Unit>) {
        if (result is Outcome.Success) delay(policy.settle)
        refresh()
    }

    private fun expect(command: PlayerCommand) {
        val now = clock.elapsedNanos()
        current.update { state ->
            val player = state.player ?: return@update state
            state.copy(player = player.expecting(command, state.positionAt(now)), anchoredAtNanos = now)
        }
    }

    private fun ticksEvery(period: Duration?): Flow<Unit> = period?.let(::tickerFlow) ?: emptyFlow()

    private suspend fun load() {
        val seen = commands.get()
        val result = client.state()
        if (commands.get() != seen) return
        val now = clock.elapsedNanos()
        current.update { it.applied(result, now) }
    }

    private suspend fun FlowCollector<Artwork?>.loadArtwork(version: String) {
        if (version.isEmpty()) return emit(null)
        var attempt = 0L
        do {
            val bytes = client.artwork(version).getOrNull()
            emit(bytes?.let { Artwork(version, it) })
            if (bytes == null) delay(ARTWORK_BACKOFF.delayFor(attempt++))
        } while (bytes == null)
    }

    private fun activityOf(state: PlayerState): PlayerActivity = when {
        !state.active -> PlayerActivity.IDLE
        state.player?.status == PlaybackStatus.PLAYING -> PlayerActivity.PLAYING
        else -> PlayerActivity.PAUSED
    }

    private companion object {
        val ARTWORK_BACKOFF = Backoff(max = 5.minutes)
    }
}

internal fun PlayerState.applied(result: Outcome<StationPlayer>, nowNanos: Long): PlayerState = when (result) {
    is Outcome.Success -> PlayerState(loading = false, player = result.value, failure = null, anchoredAtNanos = nowNanos)
    is Outcome.Failure -> copy(loading = false, failure = result.failure)
}
