package dev.proflyder.home.feature.music.bulb

import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MotionFramesTest {
    private val output = FloatArray(MotionPacket.CONTROLS)

    @Test
    fun framesPlayOnlyAfterThePrefillAndInOrder() {
        val frames = MotionFrames(prefill = 3, limit = 10)
        frames.accept(packet(epoch = 1, values = listOf(10, 20)))
        assertFalse(frames.next(output))
        frames.accept(packet(epoch = 1, values = listOf(30)))
        assertTrue(frames.next(output))
        assertEquals(10 / 255f, output[0], 0f)
        assertTrue(frames.next(output))
        assertEquals(20 / 255f, output[0], 0f)
    }

    @Test
    fun anUnderrunWaitsForTheBufferToRefill() {
        val frames = MotionFrames(prefill = 2, limit = 10)
        frames.accept(packet(epoch = 1, values = listOf(1, 2)))
        assertTrue(frames.next(output))
        assertTrue(frames.next(output))
        assertFalse(frames.next(output))
        frames.accept(packet(epoch = 1, values = listOf(3)))
        assertFalse(frames.next(output))
    }

    @Test
    fun aNewEpochOrAStopDropsStaleFrames() {
        val frames = MotionFrames(prefill = 1, limit = 10)
        frames.accept(packet(epoch = 1, values = listOf(1, 2, 3)))
        frames.accept(packet(epoch = 2, values = listOf(9)))
        assertEquals(1, frames.buffered)
        frames.accept(MotionPacket(MotionKind.STOP, epoch = 2, seq = 0))
        assertEquals(0, frames.buffered)
        assertFalse(frames.next(output))
    }

    @Test
    fun aBacklogSkipsAheadToStayInTime() {
        val frames = MotionFrames(prefill = 4, limit = 8)
        frames.accept(packet(epoch = 1, values = (1..9).toList()))
        assertEquals(4, frames.buffered)
        assertTrue(frames.next(output))
        assertEquals(6 / 255f, output[0], 0f)
    }

    @Test
    fun idlePacketsKeepTheBuffer() {
        val frames = MotionFrames(prefill = 1, limit = 10)
        frames.accept(packet(epoch = 1, values = listOf(5)))
        frames.accept(MotionPacket(MotionKind.IDLE, epoch = 1, seq = 1))
        assertEquals(1, frames.buffered)
    }

    private fun packet(epoch: Int, values: List<Int>): MotionPacket {
        val bytes = ByteArray(values.size * MotionPacket.CONTROLS)
        values.forEachIndexed { index, value -> bytes[index * MotionPacket.CONTROLS] = value.toByte() }
        return MotionPacket(MotionKind.FRAMES, epoch, 0, bytes)
    }
}
