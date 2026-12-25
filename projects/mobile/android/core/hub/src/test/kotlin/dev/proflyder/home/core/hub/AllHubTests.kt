package dev.proflyder.home.core.hub

import dev.proflyder.home.core.hub.connector.AppConnectorTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    AppConnectorTest::class,
    FrameStreamTest::class,
    HubChannelTest::class,
    HubDialerTest::class,
    HubNodeTest::class,
)
class AllHubTests
