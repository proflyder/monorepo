package dev.proflyder.home.core.model

enum class MotionKind {
    FRAMES,
    STOP,
    IDLE,
}

class MotionPacket(
    val kind: MotionKind,
    val epoch: Int,
    val seq: Long,
    private val controls: ByteArray = ByteArray(0),
) {
    init {
        require(controls.size % CONTROLS == 0)
    }

    val frames: Int get() = controls.size / CONTROLS

    fun copyFrame(frame: Int, output: FloatArray) {
        val base = frame * CONTROLS
        repeat(CONTROLS) { output[it] = (controls[base + it].toInt() and BYTE_MASK) / BYTE_MAX }
    }

    companion object {
        const val CONTROLS = 10
        const val MAX_FRAMES = 25
        private const val BYTE_MASK = 0xFF
        private const val BYTE_MAX = 255f
    }
}
