package dev.proflyder.home.feature.chat.presentation

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.drawable.BitmapDrawable
import android.os.Looper
import android.widget.ImageView
import androidx.fragment.app.FragmentActivity
import dev.proflyder.home.core.model.ChatAttachment
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.model.ChatPage
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.theme.AppTheme
import dev.proflyder.home.core.theme.AppThemes
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.data.AndroidChatMedia
import dev.proflyder.home.feature.chat.data.FakeChatClient
import dev.proflyder.home.feature.chat.data.ConversationKey
import dev.proflyder.home.feature.chat.data.everywhere
import dev.proflyder.home.feature.chat.data.LiveChatRepository
import dev.proflyder.home.feature.chat.data.LiveChatSessionsRepository
import dev.proflyder.home.feature.chat.data.MemoryOutboxStore
import dev.proflyder.home.feature.chat.data.SessionActions
import dev.proflyder.home.feature.chat.data.decodeThumbnail
import dev.proflyder.home.feature.chat.impl.R
import java.io.ByteArrayOutputStream
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.flow
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "ru-w411dp-h891dp-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ChatImageFragmentTest {
    private val photo = jpeg()
    private val client = FakeChatClient().apply {
        sessions = ChatFixtures.sessions.toMutableList()
        events = flow { awaitCancellation() }
        download = Outcome.Success(photo)
        page = Outcome.Success(ChatPage(listOf(photoMessage()), hasMore = false, cursor = 1))
    }

    @Test
    fun aPhotoInTheConversationIsDecodedForItsMeasuredWidth() {
        val app = RuntimeEnvironment.getApplication() as ChatTestApplication
        app.viewModel = conversation(app)
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        AppThemes.applyTo(activity, AppTheme.EMERALD)
        activity.supportFragmentManager.beginTransaction().add(android.R.id.content, ChatFragment()).commitNow()
        val image = awaitImage(activity)
        val bitmap = (image.drawable as BitmapDrawable).bitmap
        ChatShots.save("chat-photo-bubble", activity.window.decorView)
        assertTrue("bitmap ${bitmap.width} px in a view of ${image.width} px", bitmap.width >= image.width)
    }

    @Test
    fun aThumbnailNeedsAPositiveWidth() {
        val file = File.createTempFile("photo", ".jpg").apply { writeBytes(photo) }
        assertNull(decodeThumbnail(file, -1))
        assertNull(decodeThumbnail(file, 0))
    }

    private fun conversation(app: ChatTestApplication): ChatViewModel {
        val scope = CoroutineScope(Dispatchers.Main)
        val sessions = LiveChatSessionsRepository(client.everywhere(), scope)
        val repository = LiveChatRepository(SESSION, client, MemoryOutboxStore(), scope, OpenGate)
        val sources = ConversationSources(ConversationKey(null, SESSION), repository, sessions, SessionActions(sessions) { })
        return ChatViewModel(sources, AndroidChatMedia(app, client), SilentCapture, SilentPlayer)
    }

    private fun awaitImage(activity: FragmentActivity): ImageView {
        repeat(ATTEMPTS) {
            shadowOf(Looper.getMainLooper()).idle()
            activity.findViewById<ImageView>(R.id.chat_image)?.takeIf { it.drawable != null }?.let { return it }
            Thread.sleep(STEP_MILLIS)
        }
        error("the photo was not drawn")
    }

    private fun photoMessage() = ChatFixtures.message("m1", 1, ChatRole.USER, "")
        .copy(attachments = listOf(ChatAttachment("f1", ChatAttachmentKind.IMAGE, "image/jpeg", photo.size.toLong(), "photo.jpg", null)))

    private fun jpeg(): ByteArray {
        val bitmap = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(Color.rgb(46, 125, 160))
        canvas.drawCircle(WIDTH / 2f, HEIGHT / 2f, HEIGHT / 4f, Paint().apply { color = Color.rgb(255, 213, 79) })
        return ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray()
    }

    private companion object {
        const val SESSION = "s_k3s"
        const val WIDTH = 2048
        const val HEIGHT = 1536
        const val ATTEMPTS = 200
        const val STEP_MILLIS = 20L
    }
}
