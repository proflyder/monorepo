package dev.proflyder.home.feature.assistant

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    AssistantPanelRowsTest::class,
    AssistantPanelViewModelTest::class,
    AssistantPanelScreenshotTest::class,
)
class AllAssistantPanelTests
