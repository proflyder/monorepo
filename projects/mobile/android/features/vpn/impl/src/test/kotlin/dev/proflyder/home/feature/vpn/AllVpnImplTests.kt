package dev.proflyder.home.feature.vpn

import dev.proflyder.home.feature.vpn.connect.AutoConnectCoordinatorTest
import dev.proflyder.home.feature.vpn.connect.AutoConnectPolicyTest
import dev.proflyder.home.feature.vpn.connect.TunnelHoldTest
import dev.proflyder.home.feature.vpn.connect.VpnRouteConditionTest
import dev.proflyder.home.feature.vpn.data.RemoteVpnProfilesTest
import dev.proflyder.home.feature.vpn.data.StoredVpnProfileTest
import dev.proflyder.home.feature.vpn.data.VpnCertificateStoreTest
import dev.proflyder.home.feature.vpn.data.VpnProblemsTest
import dev.proflyder.home.feature.vpn.data.VpnProfileSyncTest
import dev.proflyder.home.feature.vpn.environment.AndroidNetworkEnvironmentTest
import dev.proflyder.home.feature.vpn.environment.EnvironmentClassifierTest
import dev.proflyder.home.feature.vpn.environment.EnvironmentRulesTest
import dev.proflyder.home.feature.vpn.environment.HomeProbeTest
import dev.proflyder.home.feature.vpn.presentation.VpnProfileActionsTest
import dev.proflyder.home.feature.vpn.presentation.VpnScreenshotTest
import dev.proflyder.home.feature.vpn.presentation.VpnToolbarScreenshotTest
import dev.proflyder.home.feature.vpn.presentation.VpnViewModelTest
import dev.proflyder.home.feature.vpn.transport.HomeTunnelTest
import dev.proflyder.home.feature.vpn.transport.TransportProtocolsTest
import dev.proflyder.home.feature.vpn.tunnel.ChainVpnControllerTest
import dev.proflyder.home.feature.vpn.tunnel.VpnNotificationIntentTest
import dev.proflyder.home.feature.vpn.tunnel.VpnStatusServiceTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    VpnScreenshotTest::class,
    VpnToolbarScreenshotTest::class,
    StoredVpnProfileTest::class,
    TransportProtocolsTest::class,
    EnvironmentRulesTest::class,
    EnvironmentClassifierTest::class,
    HomeProbeTest::class,
    AutoConnectPolicyTest::class,
    AutoConnectCoordinatorTest::class,
    VpnRouteConditionTest::class,
    ChainVpnControllerTest::class,
    VpnNotificationIntentTest::class,
    VpnProblemsTest::class,
    RemoteVpnProfilesTest::class,
    VpnProfileSyncTest::class,
    VpnViewModelTest::class,
    HomeTunnelTest::class,
    AndroidNetworkEnvironmentTest::class,
    VpnProfileActionsTest::class,
    TunnelHoldTest::class,
    VpnCertificateStoreTest::class,
    VpnStatusServiceTest::class,
)
class AllVpnImplTests
