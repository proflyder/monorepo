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
    private val slots = Array(limit + MotionPacket.MAX_FRAMES) { FloatArray(MotionPacket.CONTROLS) }
    private var head = 0
    private var size = 0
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
        primed = (primed || size >= prefill) && size > 0
        if (primed) slots[head].copyInto(output)
        if (primed) drop(1)
        return primed
    }

    val buffered: Int get() = synchronized(lock) { size }

    private fun enqueue(packet: MotionPacket) {
        repeat(packet.frames) { index -> packet.copyFrame(index, slots[(head + size++) % slots.size]) }
        if (size > limit) drop(size - prefill)
    }

    private fun drop(count: Int) {
        head = (head + count) % slots.size
        size -= count
    }

    private fun restart(next: Int) {
        epoch = next
        primed = false
        head = 0
        size = 0
    }

    companion object {
        const val PREFILL = 8
        const val LIMIT = 40
        private const val NO_EPOCH = -1
    }
}
