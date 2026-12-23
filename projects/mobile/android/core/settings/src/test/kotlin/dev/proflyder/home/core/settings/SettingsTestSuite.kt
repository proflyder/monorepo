package dev.proflyder.home.core.settings

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    UndecryptableDataSweeperTest::class,
    PortablePreferencesTest::class,
    CipherFailuresTest::class,
    StoredTokenSourceTest::class,
)
class SettingsTestSuite
