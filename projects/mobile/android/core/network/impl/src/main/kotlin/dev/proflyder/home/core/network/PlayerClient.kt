package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.ResponseBody
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Query

@Serializable
internal data class StationPlayerDto(
    val configured: Boolean = false,
    val available: Boolean = false,
    val state: String = "",
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val source: String = "",
    val artwork: String = "",
    val durationMs: Long = 0,
    val positionMs: Long = 0,
    val positionAt: Long = 0,
    val serverTime: Long = 0,
    val volume: Int = 0,
    val muted: Boolean = false,
    val actions: List<String> = emptyList(),
)

@Serializable
internal data class PlayerAckDto(val ok: Boolean = false)

internal interface PlayerApi {
    @Idempotent
    @GET("v1/player")
    suspend fun state(): Outcome<StationPlayerDto>

    @POST("v1/player/command")
    suspend fun command(@Body body: JsonObject): Outcome<PlayerAckDto>

    @Idempotent
    @GET("v1/player/artwork")
    suspend fun artwork(@Query("v") version: String): Outcome<ResponseBody>
}

internal fun StationPlayerDto.toDomain(): StationPlayer {
    val status = if (available) state.toPlaybackStatus(title.isNotEmpty()) else PlaybackStatus.UNAVAILABLE
    return StationPlayer(
        configured = configured,
        status = status,
        title = title,
        artist = artist,
        album = album,
        source = source,
        artwork = artwork,
        durationMs = durationMs.coerceAtLeast(0),
        positionMs = positionAtServerTime(status),
        volume = volume.coerceIn(0, MAX_VOLUME),
        muted = muted,
        actions = actions.mapNotNull(::playerAction).toSet(),
    )
}

private fun StationPlayerDto.positionAtServerTime(status: PlaybackStatus): Long {
    val drift = if (status == PlaybackStatus.PLAYING && positionAt > 0) serverTime - positionAt else 0
    val position = positionMs + drift.coerceAtLeast(0)
    return if (durationMs > 0) position.coerceIn(0, durationMs) else position.coerceAtLeast(0)
}

private fun String.toPlaybackStatus(loaded: Boolean): PlaybackStatus = when {
    this == "playing" -> PlaybackStatus.PLAYING
    this == "paused" -> PlaybackStatus.PAUSED
    loaded && this in RESUMABLE_STATES -> PlaybackStatus.PAUSED
    this in OFF_STATES -> PlaybackStatus.OFF
    else -> PlaybackStatus.IDLE
}

private val RESUMABLE_STATES = setOf("idle", "on")
private val OFF_STATES = setOf("off", "standby")

private fun playerAction(wire: String): PlayerAction? = when (wire) {
    "play_pause" -> PlayerAction.PLAY_PAUSE
    "next" -> PlayerAction.NEXT
    "previous" -> PlayerAction.PREVIOUS
    "seek" -> PlayerAction.SEEK
    "volume" -> PlayerAction.VOLUME
    "mute" -> PlayerAction.MUTE
    else -> null
}

internal fun PlayerCommand.toWire(): JsonObject = buildJsonObject {
    when (val command = this@toWire) {
        PlayerCommand.PlayPause -> put("action", "play_pause")
        PlayerCommand.Play -> put("action", "play")
        PlayerCommand.Pause -> put("action", "pause")
        PlayerCommand.Next -> put("action", "next")
        PlayerCommand.Previous -> put("action", "previous")
        is PlayerCommand.Seek -> putSeek(command)
        is PlayerCommand.Volume -> putVolume(command)
        is PlayerCommand.Mute -> putMute(command)
    }
}

private fun kotlinx.serialization.json.JsonObjectBuilder.putSeek(command: PlayerCommand.Seek) {
    put("action", "seek")
    put("positionMs", command.positionMs.coerceAtLeast(0))
}

private fun kotlinx.serialization.json.JsonObjectBuilder.putVolume(command: PlayerCommand.Volume) {
    put("action", "volume")
    put("level", command.level.coerceIn(0, MAX_VOLUME))
}

private fun kotlinx.serialization.json.JsonObjectBuilder.putMute(command: PlayerCommand.Mute) {
    put("action", "mute")
    put("muted", command.muted)
}

private const val MAX_VOLUME = 100

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpPlayerClient(private val http: HomeHttp) : PlayerClient {
    private val api: PlayerApi by lazy { http.rest(PlayerApi::class, Target.Control) }

    override suspend fun state(): Outcome<StationPlayer> = api.state().mapResult { it.toDomain() }

    override suspend fun send(command: PlayerCommand): Outcome<Unit> = api.command(command.toWire()).mapResult { }

    override suspend fun artwork(version: String): Outcome<ByteArray> =
        api.artwork(version).mapResult { body -> body.use { it.bytes() } }
}
