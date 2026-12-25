package dev.proflyder.home.core.hub.connector

import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.closingOnCancel
import java.io.Closeable
import java.io.InputStream
import java.io.OutputStream
import java.net.Socket
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select

internal class BytePump(private val client: Socket, private val stream: AppStream) {
    private val both = Closeable {
        stream.abort()
        client.close()
    }

    suspend fun run() = coroutineScope {
        val up = launch { copy(client.getInputStream(), stream.output) }
        val down = launch { copy(stream.input, client.getOutputStream()) }
        select {
            up.onJoin { down.cancel() }
            down.onJoin { up.cancel() }
        }
    }

    private suspend fun copy(from: InputStream, to: OutputStream) = closingOnCancel(both) {
        runCatching { transfer(from, to) }
        Unit
    }

    private fun transfer(from: InputStream, to: OutputStream) {
        val buffer = ByteArray(BUFFER_BYTES)
        var count = from.read(buffer)
        while (count >= 0) {
            to.write(buffer, 0, count)
            to.flush()
            count = from.read(buffer)
        }
    }

    private companion object {
        const val BUFFER_BYTES = 16 * 1024
    }
}
