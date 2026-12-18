package dev.proflyder.home.feature.music.bulb

import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket

internal fun interface LiveControls {
    fun next(output: FloatArray): Boolean
}

internal class MotionFrames(
    private val prefill: Int = PREFILL,
    private val limit: Int = LIMIT,
) : LiveControls {
    private val lock = Any()
    private val queue = ArrayDeque<FloatArray>()
    private var epoch = NO_EPOCH
    private var primed = false

    fun accept(packet: MotionPacket) = synchronized(lock) {
        if (packet.epoch != epoch) restart(packet.epoch)
        when (packet.kind) {
            MotionKind.FRAMES -> enqueue(packet)
            MotionKind.STOP -> restart(NO_EPOCH)
            MotionKind.IDLE -> Unit
        }
    }

    fun reset() = synchronized(lock) { restart(NO_EPOCH) }

    override fun next(output: FloatArray): Boolean = synchronized(lock) { take(output) }

    private fun take(output: FloatArray): Boolean {
        primed = primed || queue.size >= prefill
        val frame = if (primed) queue.removeFirstOrNull() else null
        primed = frame != null
        frame?.copyInto(output)
        return frame != null
    }

    val buffered: Int get() = synchronized(lock) { queue.size }

    private fun enqueue(packet: MotionPacket) {
        repeat(packet.frames) { index -> queue.addLast(FloatArray(MotionPacket.CONTROLS).also { packet.copyFrame(index, it) }) }
        if (queue.size > limit) repeat(queue.size - prefill) { queue.removeFirst() }
    }

    private fun restart(next: Int) {
        epoch = next
        primed = false
        queue.clear()
    }

    companion object {
        const val PREFILL = 8
        const val LIMIT = 40
        private const val NO_EPOCH = -1
    }
}
