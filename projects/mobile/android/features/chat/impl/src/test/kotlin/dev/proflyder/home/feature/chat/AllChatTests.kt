package dev.proflyder.home.feature.chat

import dev.proflyder.home.feature.chat.data.ChatRepositoryTest
import dev.proflyder.home.feature.chat.data.ChatTimelineTest
import dev.proflyder.home.feature.chat.data.OutboxCodecTest
import dev.proflyder.home.feature.chat.presentation.ChatCardsTest
import dev.proflyder.home.feature.chat.presentation.ChatImageFragmentTest
import dev.proflyder.home.feature.chat.presentation.ChatItemsTest
import dev.proflyder.home.feature.chat.presentation.ChatMarkdownTest
import dev.proflyder.home.feature.chat.presentation.ChatScreenshotTest
import dev.proflyder.home.feature.chat.presentation.ChatViewModelsTest
import dev.proflyder.home.feature.chat.presentation.ChatSessionsScreenshotTest
import dev.proflyder.home.feature.chat.presentation.ChatScrollTest
import dev.proflyder.home.feature.chat.presentation.ChatSearchBackTest
import dev.proflyder.home.feature.chat.presentation.PreviewTextTest
import dev.proflyder.home.feature.chat.presentation.SwipeReplyMathTest
import dev.proflyder.home.feature.chat.data.AndroidChatMediaTest
import dev.proflyder.home.feature.chat.presentation.ChatTextsTest
import dev.proflyder.home.feature.chat.presentation.ChatVoicePlayerTest
import dev.proflyder.home.feature.chat.data.ChatComponentsTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    ChatTimelineTest::class,
    OutboxCodecTest::class,
    ChatRepositoryTest::class,
    AndroidChatMediaTest::class,
    ChatTextsTest::class,
    ChatComponentsTest::class,
    ChatVoicePlayerTest::class,
    ChatItemsTest::class,
    ChatCardsTest::class,
    ChatImageFragmentTest::class,
    ChatMarkdownTest::class,
    ChatScreenshotTest::class,
    ChatViewModelsTest::class,
    ChatSessionsScreenshotTest::class,
    ChatScrollTest::class,
    ChatSearchBackTest::class,
    SwipeReplyMathTest::class,
    PreviewTextTest::class,
)
class AllChatTests
