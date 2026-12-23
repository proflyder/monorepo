package dev.proflyder.home.feature.update

import dev.proflyder.home.feature.update.presentation.UpdatePromptDialogTest
import dev.proflyder.home.feature.update.presentation.UpdatePromptScreenshotTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    UpdateCoordinatorTest::class,
    UpdatePromptDialogTest::class,
    UpdatePromptScreenshotTest::class,
)
class AllUpdateTests
