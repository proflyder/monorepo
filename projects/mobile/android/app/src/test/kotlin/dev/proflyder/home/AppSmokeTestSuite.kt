package dev.proflyder.home

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    MainActivitySmokeTest::class,
    AppGraphBindingsTest::class,
    AlarmPickerRecreationTest::class,
    ConnectionSettingsClearTest::class,
    BackupRulesTest::class,
)
class AppSmokeTestSuite
