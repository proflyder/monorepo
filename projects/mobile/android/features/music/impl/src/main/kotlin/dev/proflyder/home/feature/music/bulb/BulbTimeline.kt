package dev.proflyder.home.feature.music.bulb

internal interface MotionPort {
    fun controls(values: FloatArray)

    fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean
}

internal class BulbTimeline(private val motion: MotionPort) {
    private val controls = FloatArray(AmbientControls.SIZE)
    private val snapshot = FloatArray(SNAPSHOT)
    private var origin = UNSET
    private var fed = 0L
    private var scene: BulbScene? = null
    private var ambient = AmbientControls(BulbScene())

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
            ambient.at(fed, controls)
            motion.controls(controls)
        }
        if (fed == 0L || !motion.sample(fed * MICROS_PER_TICK, aspect, snapshot)) return null
        next.palette?.writeInto(snapshot)
        return snapshot
    }

    companion object {
        const val SNAPSHOT = 64
        const val HISTORY = 50L
        const val TICK_NANOS = 10_000_000L
        private const val MICROS_PER_TICK = 10_000L
        private const val UNSET = Long.MIN_VALUE
    }
}
