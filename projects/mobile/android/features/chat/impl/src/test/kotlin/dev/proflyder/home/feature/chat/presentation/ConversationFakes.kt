package dev.proflyder.home.feature.chat.presentation

import android.graphics.Bitmap
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.network.RouteGate
import dev.proflyder.home.feature.chat.data.AttachmentSource
import dev.proflyder.home.feature.chat.data.ChatMedia
import dev.proflyder.home.feature.chat.data.LocalAttachment
import dev.proflyder.home.feature.chat.data.MediaRef
import dev.proflyder.home.feature.chat.data.Prepared
import dev.proflyder.home.feature.chat.data.VoiceCapture
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

internal object OpenGate : RouteGate {
    override suspend fun await() = Unit
}

internal object NoMedia : ChatMedia {
    override fun newVoiceFile(): File = File.createTempFile("voice", ".wav")

    override suspend fun prepareImage(source: AttachmentSource): Prepared = Prepared.Rejected("chat_attachment_unsupported")

    override suspend fun prepareFile(source: AttachmentSource): Prepared = Prepared.Rejected("chat_attachment_unsupported")

    override suspend fun thumbnail(media: MediaRef, width: Int): Bitmap? = null

    override suspend fun waveLevels(media: MediaRef, bars: Int): FloatArray? = null

    override suspend fun localPath(media: MediaRef): String? = null

    override suspend fun discard(attachment: LocalAttachment) = Unit
}

internal class PreparedMedia : ChatMedia by NoMedia {
    val discarded = mutableListOf<String>()

    override suspend fun prepareImage(source: AttachmentSource): Prepared =
        Prepared.Ready(LocalAttachment(source.uri, ChatAttachmentKind.IMAGE, "image/jpeg", source.uri, 1))

    override suspend fun discard(attachment: LocalAttachment) {
        discarded += attachment.path
    }
}

internal object SilentCapture : VoiceCapture {
    override fun start(scope: CoroutineScope): Boolean = false

    override fun elapsedMillis(): Long = 0

    override suspend fun stop(): LocalAttachment? = null

    override fun cancel() = Unit
}

internal object SilentPlayer : VoicePlayer {
    override val playback: StateFlow<VoicePlayback?> = MutableStateFlow(null)

    override fun toggle(scope: CoroutineScope, mediaKey: String, path: String): Boolean = true

    override fun release() = Unit
}
