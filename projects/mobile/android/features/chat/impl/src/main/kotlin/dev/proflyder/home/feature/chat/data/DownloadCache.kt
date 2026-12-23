package dev.proflyder.home.feature.chat.data

import java.io.File
import java.util.UUID

internal class DownloadCache(private val directory: File, private val limitBytes: Long = LIMIT_BYTES) {
    fun find(id: String): File? = File(directory, id).takeIf { it.isFile }?.also { it.setLastModified(System.currentTimeMillis()) }

    fun save(id: String, bytes: ByteArray): File? {
        directory.mkdirs()
        val partial = File(directory, "$id.${UUID.randomUUID()}$PARTIAL")
        partial.writeBytes(bytes)
        val target = File(directory, id)
        if (!partial.renameTo(target)) return null.also { partial.delete() }
        trim(target)
        return target
    }

    private fun trim(newest: File) {
        var size = 0L
        directory.listFiles().orEmpty()
            .sortedByDescending { if (it == newest) Long.MAX_VALUE else it.lastModified() }
            .filter { file -> (size + file.length()).also { size = it } > limitBytes && file != newest }
            .forEach { it.delete() }
    }

    private companion object {
        const val PARTIAL = ".partial"
        const val LIMIT_BYTES = 64L * 1024 * 1024
    }
}
