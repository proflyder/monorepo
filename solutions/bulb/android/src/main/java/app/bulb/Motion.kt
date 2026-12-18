package app.bulb

class Motion(rate: Int, private val channels: Int) : java.io.Closeable {
    companion object {
        const val CONTROLS = 10
        const val SNAPSHOT = 64
        init { System.loadLibrary("bulb_bridge") }
        fun external(): Motion = Motion(0, 0)
    }
    private val owner = Thread.currentThread()
    private external fun create(rate: Int, channels: Int): Long
    private external fun gainNative(id: Long, gain: Float): Int
    fun setSourceGain(gain: Float) {
        require(gain in 0f..1f)
        check(gainNative(current(), gain) == 0)
    }
    private external fun closeNative(id: Long): Int
    private external fun resetNative(id: Long): Int
    private external fun pushNative(id: Long, data: FloatArray, frames: Int): Int
    private external fun controlsNative(id: Long, values: FloatArray): Int
    fun controls(values: FloatArray) {
        require(channels == 0 && values.size == CONTROLS)
        check(controlsNative(current(), values) == 0)
    }
    private external fun sampleNative(id: Long, us: Long, aspect: Float, output: FloatArray): Int
    private var handle = create(rate, channels).also { require(it != 0L) }
    private var scratch = FloatArray(0)
    private fun current(): Long {
        check(Thread.currentThread() === owner && handle != 0L)
        return handle
    }
    fun push(pcm: FloatArray) {
        val id = current()
        require(channels > 0 && pcm.size % channels == 0)
        val frames = pcm.size / channels
        require(frames in 1..48000)
        val src = if (channels == 2) pcm else {
            if (scratch.size < 2 * frames) scratch = FloatArray(2 * frames)
            pcm.copyInto(scratch)
        }
        check(pushNative(id, src, frames) == 0)
    }
    fun reset() { check(resetNative(current()) == 0) }
    fun sample(timeUs: Long, aspect: Float, output: FloatArray): Boolean {
        val code = sampleNative(current(), timeUs, aspect, output)
        if (code == -3) return false
        check(code == 0)
        return true
    }
    override fun close() {
        if (handle == 0L) return
        check(closeNative(current()) == 0)
        handle = 0L
    }
}
