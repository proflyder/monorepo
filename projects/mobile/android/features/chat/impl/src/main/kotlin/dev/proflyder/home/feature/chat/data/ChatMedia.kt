package dev.proflyder.home.feature.chat.data

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.annotation.RequiresApi
import androidx.core.net.toUri
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.network.ChatClient
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal sealed interface Prepared {
    data class Ready(val attachment: LocalAttachment) : Prepared

    data class Rejected(val key: String) : Prepared
}

internal const val REJECT_TOO_LARGE = "chat_attachment_too_large"
internal const val REJECT_UNSUPPORTED = "chat_attachment_unsupported"
internal const val REJECT_UNREADABLE = "chat_attachment_unreadable"
internal const val REJECT_TOO_MANY = "chat_too_many_attachments"

@JvmInline
internal value class AttachmentSource(val uri: String)

internal data class MediaRef(val id: String?, val path: String?)

internal interface ChatMedia {
    fun newVoiceFile(): File

    suspend fun prepareImage(source: AttachmentSource): Prepared

    suspend fun prepareFile(source: AttachmentSource): Prepared

    suspend fun thumbnail(media: MediaRef, width: Int): Bitmap?

    suspend fun waveLevels(media: MediaRef, bars: Int): FloatArray?

    suspend fun localPath(media: MediaRef): String?

    suspend fun discard(attachment: LocalAttachment)
}

internal class AndroidChatMedia(
    private val context: Context,
    private val client: ChatClient,
) : ChatMedia {
    private val directory: File by lazy { File(context.filesDir, MEDIA_DIR).apply { mkdirs() } }
    private val downloads: DownloadCache by lazy { DownloadCache(File(context.cacheDir, MEDIA_DIR)) }

    override fun newVoiceFile(): File = newFile(VOICE_EXTENSION)

    override suspend fun thumbnail(media: MediaRef, width: Int): Bitmap? =
        fileOf(media)?.let { withContext(Dispatchers.IO) { decodeThumbnail(it, width) } }

    override suspend fun waveLevels(media: MediaRef, bars: Int): FloatArray? =
        fileOf(media)?.let { withContext(Dispatchers.IO) { VoiceLevels.of(it, bars) } }

    override suspend fun localPath(media: MediaRef): String? = fileOf(media)?.path

    private suspend fun fileOf(media: MediaRef): File? =
        media.path?.let(::File)?.takeIf { it.isFile } ?: media.id?.let { fileFor(it) }

    override suspend fun discard(attachment: LocalAttachment) {
        withContext(Dispatchers.IO) { File(attachment.path).delete() }
    }

    suspend fun sweep(used: Set<String>, before: Long) = withContext(Dispatchers.IO) {
        directory.listFiles().orEmpty()
            .filter { it.path !in used && it.lastModified() < before }
            .forEach { it.delete() }
    }

    private fun newFile(extension: String): File = File(directory, "local-${UUID.randomUUID()}.$extension")

    private suspend fun fileFor(id: String): File? = withContext(Dispatchers.IO) { downloads.find(id) ?: download(id) }

    private suspend fun download(id: String): File? = when (val result = client.download(id)) {
        is Outcome.Success -> runCatching { downloads.save(id, result.value) }.getOrNull()
        is Outcome.Failure -> null
    }

    override suspend fun prepareImage(source: AttachmentSource): Prepared =
        withContext(Dispatchers.IO) { imageFrom(source.uri.toUri()) }

    override suspend fun prepareFile(source: AttachmentSource): Prepared =
        withContext(Dispatchers.IO) { fileFrom(source.uri.toUri()) }

    private fun imageFrom(uri: Uri): Prepared {
        val bitmap = runCatching { decodeScaled(uri) }.getOrNull() ?: return Prepared.Rejected(REJECT_UNSUPPORTED)
        val file = newFile(JPEG_EXTENSION)
        file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it) }
        bitmap.recycle()
        return Prepared.Ready(LocalAttachment(file.path, ChatAttachmentKind.IMAGE, JPEG_MIME, file.name, file.length()))
    }

    private fun fileFrom(uri: Uri): Prepared {
        val mime = context.contentResolver.getType(uri)?.lowercase().orEmpty()
        if (mime !in TEXT_MIMES) return Prepared.Rejected(REJECT_UNSUPPORTED)
        return runCatching { textFrom(uri, mime) }.getOrElse { Prepared.Rejected(REJECT_UNREADABLE) }
    }

    private fun textFrom(uri: Uri, mime: String): Prepared {
        val bytes = context.contentResolver.openInputStream(uri)?.use { readUpTo(it, MAX_FILE_BYTES + 1) }
        return when {
            bytes == null -> Prepared.Rejected(REJECT_UNREADABLE)
            bytes.size > MAX_FILE_BYTES -> Prepared.Rejected(REJECT_TOO_LARGE)
            else -> Prepared.Ready(saveFile(bytes, mime, displayName(uri)))
        }
    }

    private fun saveFile(bytes: ByteArray, mime: String, name: String): LocalAttachment {
        val file = newFile(TEXT_EXTENSION)
        file.writeBytes(bytes)
        return LocalAttachment(file.path, ChatAttachmentKind.FILE, mime, name, bytes.size.toLong())
    }

    private fun readUpTo(stream: InputStream, limit: Int): ByteArray {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(BUFFER_BYTES)
        while (out.size() < limit) {
            val read = stream.read(buffer, 0, minOf(buffer.size, limit - out.size()))
            if (read < 0) break
            out.write(buffer, 0, read)
        }
        return out.toByteArray()
    }

    private fun displayName(uri: Uri): String =
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0).orEmpty() else ""
        }.orEmpty()

    private fun decodeScaled(uri: Uri): Bitmap? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) decodeUpright(uri) else decodeStored(uri)

    @RequiresApi(Build.VERSION_CODES.P)
    private fun decodeUpright(uri: Uri): Bitmap =
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            decoder.setTargetSampleSize(sampleSize(maxOf(info.size.width, info.size.height)))
        }

    private fun decodeStored(uri: Uri): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        val largest = maxOf(bounds.outWidth, bounds.outHeight)
        if (largest <= 0) return null
        val options = BitmapFactory.Options().apply { inSampleSize = sampleSize(largest) }
        return context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
    }

    private fun sampleSize(largest: Int): Int =
        generateSequence(1) { it * 2 }.first { largest / it <= MAX_IMAGE_SIDE }

    private companion object {
        const val MEDIA_DIR = "chat-media"
        const val VOICE_EXTENSION = "wav"
        const val JPEG_EXTENSION = "jpg"
        const val TEXT_EXTENSION = "txt"
        const val JPEG_MIME = "image/jpeg"
        const val JPEG_QUALITY = 85
        const val MAX_IMAGE_SIDE = 2048
        const val MAX_FILE_BYTES = 256 * 1024
        const val BUFFER_BYTES = 8192
        val TEXT_MIMES = setOf("text/plain", "text/markdown", "text/csv", "application/json", "text/x-log")
    }
}

internal fun decodeThumbnail(file: File, targetWidth: Int): Bitmap? {
    if (targetWidth <= 0) return null
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.path, bounds)
    val sample = generateSequence(1) { it * 2 }.first { bounds.outWidth / it <= targetWidth * 2 }
    return BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })
}
