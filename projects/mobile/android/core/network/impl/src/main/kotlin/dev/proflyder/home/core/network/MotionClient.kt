package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.MotionKind
import dev.proflyder.home.core.model.MotionPacket
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.io.IOException
import kotlinx.coroutines.flow.Flow
import okio.BufferedSource

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpMotionClient(private val http: HomeHttp) : MotionClient {
    override fun packets(): Flow<MotionPacket> = http.stream(Target.Control, REQUEST, MotionDecoder)

    private companion object {
        val REQUEST = StreamRequest(path = "v1/player/motion", accept = MotionWire.CONTENT_TYPE)
    }
}

internal object MotionDecoder : StreamDecoder<MotionPacket> {
    override suspend fun decode(source: BufferedSource, emit: suspend (MotionPacket) -> Unit) {
        while (!source.exhausted()) emit(MotionWire.read(source))
    }
}

internal object MotionWire {
    const val CONTENT_TYPE = "application/x-bulb-motion"
    private const val MAGIC = 0x4D42
    private const val VERSION = 1
    private const val MAX_FRAMES = 25
    private const val BYTE_MASK = 0xFF
    private const val SHORT_MASK = 0xFFFF
    private const val INT_MASK = 0xFFFF_FFFFL

    fun read(source: BufferedSource): MotionPacket {
        if (source.readShortLe().toInt() and SHORT_MASK != MAGIC) throw IOException("motion: bad magic")
        if (source.readByte().toInt() and BYTE_MASK != VERSION) throw IOException("motion: unsupported version")
        val kind = kindOf(source.readByte().toInt() and BYTE_MASK)
        val epoch = source.readShortLe().toInt() and SHORT_MASK
        val seq = source.readIntLe().toLong() and INT_MASK
        val count = source.readByte().toInt() and BYTE_MASK
        if (count > MAX_FRAMES) throw IOException("motion: too many frames")
        val controls = source.readByteArray(count.toLong() * MotionPacket.CONTROLS)
        return MotionPacket(kind, epoch, seq, controls)
    }

    private fun kindOf(wire: Int): MotionKind = when (wire) {
        0 -> MotionKind.FRAMES
        1 -> MotionKind.STOP
        2 -> MotionKind.IDLE
        else -> throw IOException("motion: unknown packet kind $wire")
    }
}
