package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.OpenApp
import java.io.Closeable
import java.io.InputStream
import java.io.OutputStream

interface AppStream : Closeable {
    val input: InputStream
    val output: OutputStream
    val remainingSeconds: Int

    fun abort()

    companion object {
        internal suspend fun over(channel: FramedHubChannel, appId: String): HubResult<AppStream> {
            val opened = channel.request { setOpenApp(OpenApp.newBuilder().setAppId(appId)) }.then(::opened)
            if (opened !is HubResult.Success) channel.stream.abort()
            return opened.map { OpenedAppStream(channel.stream, it) }
        }

        private fun opened(reply: GuardFrame): HubResult<Int> = when {
            reply.hasOpened() -> HubResult.Success(reply.opened.remainingS)
            else -> HubResult.Failed(HubFailure.PROTOCOL)
        }
    }
}

private class OpenedAppStream(private val stream: SecureStream, override val remainingSeconds: Int) :
    AppStream,
    Closeable by stream {
    override val input: InputStream get() = stream.input
    override val output: OutputStream get() = stream.output

    override fun abort() = stream.abort()
}
