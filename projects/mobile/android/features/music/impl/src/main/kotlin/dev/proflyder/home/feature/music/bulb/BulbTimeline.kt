package dev.proflyder.home.feature.music.bulb

internal interface MotionPort : AutoCloseable {
    fun controls(values: FloatArray)

    fun gap()

    fun look(values: FloatArray)

    fun track(key: String, playing: Boolean, loudness: Float)

    fun artwork(pixels: ArtworkPixels): Boolean

    fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean

    override fun close() = Unit
}

internal data class BulbLook(val reflections: Boolean = true) {
    fun values(): FloatArray = floatArrayOf(CHROMA, RAYS, GLOW, CLARITY, OPTICS, if (reflections) 1f else 0f)

    private companion object {
        const val CHROMA = 1f
        const val RAYS = 1f
        const val GLOW = 1f
        const val CLARITY = 0.45f
        const val OPTICS = 1f
    }
}

internal class BulbTimeline(
    private val motion: MotionPort,
    private val live: LiveControls = LiveControls { false },
    look: BulbLook = BulbLook(),
) {
    private val controls = FloatArray(CONTROLS)
    private val snapshot = FloatArray(SNAPSHOT)
    private var origin = UNSET
    private var fed = 0L
    private var scene: BulbScene? = null

    init {
        motion.look(look.values())
    }

    fun advance(next: BulbScene, nowNanos: Long, aspect: Float): FloatArray? {
        if (origin == UNSET) origin = nowNanos
        if (next != scene) apply(next)
        val due = (nowNanos - origin) / TICK_NANOS
        if (due - fed > HISTORY) origin = nowNanos - (fed + HISTORY) * TICK_NANOS
        val target = (nowNanos - origin) / TICK_NANOS
        while (fed < target) {
            fed += 1
            feed()
        }
        if (fed == 0L || !motion.sample(fed * MICROS_PER_TICK, aspect, snapshot)) return null
        return snapshot
    }

    fun close() = motion.close()

    var liveTicks = 0L
        private set

    private fun apply(next: BulbScene) {
        val previous = scene
        scene = next
        val sameTrack = previous?.let { it.trackKey == next.trackKey && it.playing == next.playing && it.loudness == next.loudness } ?: false
        if (!sameTrack) motion.track(next.trackKey, next.playing, next.loudness.coerceIn(0f, 1f))
        next.artwork?.takeIf { it != previous?.artwork }?.let(motion::artwork)
    }

    private fun feed() {
        if (!live.next(controls)) return motion.gap()
        liveTicks += 1
        motion.controls(controls)
    }

    companion object {
        const val CONTROLS = 10
        const val SNAPSHOT = 64
        const val HISTORY = 50L
        const val TICK_NANOS = 10_000_000L
        private const val MICROS_PER_TICK = 10_000L
        private const val UNSET = Long.MIN_VALUE
    }
}
