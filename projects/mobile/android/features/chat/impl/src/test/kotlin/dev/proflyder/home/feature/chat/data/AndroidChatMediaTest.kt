package dev.proflyder.home.feature.chat.data

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import dev.proflyder.home.core.model.Outcome
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileNotFoundException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowContentResolver

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class AndroidChatMediaTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val client = FakeChatClient()
    private val media = AndroidChatMedia(context, client)
    private val uri: Uri = Uri.parse("content://documents/photo")

    @Test
    fun aRotatedPhotoIsUploadedUpright() = runBlocking {
        provide { ByteArrayInputStream(rotated(landscape())) }
        val prepared = media.prepareImage(AttachmentSource(uri.toString())) as Prepared.Ready
        val bitmap = BitmapFactory.decodeFile(prepared.attachment.path)
        assertEquals(HEIGHT to WIDTH, bitmap.width to bitmap.height)
    }

    @Test
    fun aVanishedDocumentIsRejected() = runBlocking {
        provide { throw FileNotFoundException("gone") }
        ShadowContentResolver.registerProviderInternal("documents", TextProvider())
        assertEquals(Prepared.Rejected(REJECT_UNSUPPORTED), media.prepareImage(AttachmentSource(uri.toString())))
        assertEquals(Prepared.Rejected(REJECT_UNREADABLE), media.prepareFile(AttachmentSource(uri.toString())))
    }

    @Test
    fun aDownloadIsKeptInTheCacheUnderItsIdOnly() = runBlocking {
        client.download = Outcome.Success(byteArrayOf(1, 2, 3))
        val path = checkNotNull(media.localPath(MediaRef("f1", null)))
        assertTrue(path.startsWith(context.cacheDir.path))
        assertArrayEquals(byteArrayOf(1, 2, 3), File(path).readBytes())
        assertEquals(listOf("f1"), checkNotNull(File(path).parentFile).list()?.toList())
    }

    @Test
    fun theOldestDownloadsLeaveWhenTheCacheIsFull() {
        val directory = File(context.cacheDir, "full")
        val cache = DownloadCache(directory, limitBytes = 25)
        listOf("a", "b", "c").forEachIndexed { age, id -> cache.save(id, ByteArray(10))?.setLastModified(1_000L * (age + 1)) }
        assertEquals(setOf("b", "c"), directory.list()?.toSet())
    }

    @Test
    fun aSweepKeepsQueuedAndNewFiles() = runBlocking {
        val files = List(3) { media.newVoiceFile().apply { writeBytes(ByteArray(1)) } }
        files.take(2).forEach { it.setLastModified(1_000L) }
        media.sweep(used = setOf(files[1].path), before = 2_000L)
        assertEquals(listOf(false, true, true), files.map { it.isFile })
    }

    private class TextProvider : ContentProvider() {
        override fun onCreate(): Boolean = true

        override fun getType(uri: Uri): String = "text/plain"

        override fun query(uri: Uri, columns: Array<String>?, where: String?, args: Array<String>?, order: String?): Cursor? = null

        override fun insert(uri: Uri, values: ContentValues?): Uri? = null

        override fun delete(uri: Uri, where: String?, args: Array<String>?): Int = 0

        override fun update(uri: Uri, values: ContentValues?, where: String?, args: Array<String>?): Int = 0
    }

    private fun provide(open: () -> ByteArrayInputStream) {
        shadowOf(context.contentResolver).registerInputStreamSupplier(uri) { open() }
    }

    private fun landscape(): ByteArray {
        val bitmap = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.GREEN) }
        return ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray()
    }

    private fun rotated(jpeg: ByteArray): ByteArray = jpeg.copyOf(2) + EXIF_ROTATE_90 + jpeg.copyOfRange(2, jpeg.size)

    private companion object {
        const val WIDTH = 64
        const val HEIGHT = 32
        val EXIF_ROTATE_90: ByteArray = (
            "ffe10022" + "457869660000" + "4d4d002a00000008" + "0001" + "011200030000000100060000" + "00000000"
            ).chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    }
}
