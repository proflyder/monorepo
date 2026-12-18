package dev.proflyder.home.feature.music.bulb

internal interface MotionPort : AutoCloseable {
    fun controls(values: FloatArray)

    fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean

    override fun close() = Unit
}

internal class BulbTimeline(
    private val motion: MotionPort,
    private val live: LiveControls = LiveControls { false },
) {
    private val controls = FloatArray(AmbientControls.SIZE)
    private val snapshot = FloatArray(SNAPSHOT)
    private var origin = UNSET
    private var fed = 0L
    private var scene: BulbScene? = null
    private var ambient = AmbientControls(BulbScene())
    private var held = HOLD

    fun advance(next: BulbScene, nowNanos: Long, aspect: Float): FloatArray? {
        if (origin == UNSET) origin = nowNanos
        if (next != scene) {
            scene = next
            ambient = AmbientControls(next)
        }
        val due = (nowNanos - origin) / TICK_NANOS
        if (due - fed > HISTORY) origin = nowNanos - (fed + HISTORY) * TICK_NANOS
        val target = (nowNanos - origin) / TICK_NANOS
        while (fed < target) {
            fed += 1
            fill(fed)
            motion.controls(controls)
        }
        if (fed == 0L || !motion.sample(fed * MICROS_PER_TICK, aspect, snapshot)) return null
        next.palette?.writeTinted(snapshot)
        return snapshot
    }

    fun close() = motion.close()

    var liveTicks = 0L
        private set

    private fun fill(tick: Long) {
        when {
            live.next(controls) -> onLive()
            held < HOLD -> holdLast()
            else -> ambient.at(tick, controls)
        }
    }

    private fun onLive() {
        held = 0
        liveTicks += 1
    }

    private fun holdLast() {
        held += 1
        controls.fill(0f, AmbientControls.FIRST_EVENT, AmbientControls.SIZE)
    }

    companion object {
        const val SNAPSHOT = 64
        const val HISTORY = 50L
        const val HOLD = 50
        const val TICK_NANOS = 10_000_000L
        private const val MICROS_PER_TICK = 10_000L
        private const val UNSET = Long.MIN_VALUE
    }
}
