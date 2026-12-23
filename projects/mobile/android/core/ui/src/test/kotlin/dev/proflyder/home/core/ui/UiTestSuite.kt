package dev.proflyder.home.core.ui

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    BarMotionTest::class,
    PickerHostTest::class,
    ScreenFabsTest::class,
    ForegroundGraceNoticePolicyTest::class,
    SecureScreenTest::class,
    SensitiveClipboardLifecycleTest::class,
    SensitiveClipboardTest::class,
    StateDialogSlotTest::class,
)
class UiTestSuite
