package dev.proflyder.home.feature.nodes

import dev.proflyder.home.feature.nodes.access.NodeBoardTest
import dev.proflyder.home.feature.nodes.connector.AccessSessionsTest
import dev.proflyder.home.feature.nodes.connector.StockAppsTest
import dev.proflyder.home.feature.nodes.connector.VpnRelayRoutesTest
import dev.proflyder.home.feature.nodes.data.DataStoreNodeStoreTest
import dev.proflyder.home.feature.nodes.enrol.EnrollerTest
import dev.proflyder.home.feature.nodes.enrol.EnrolmentRunTest
import dev.proflyder.home.feature.nodes.enrol.InviteTest
import dev.proflyder.home.feature.nodes.hub.HubNodeGatewayTest
import dev.proflyder.home.feature.nodes.identity.AndroidNodeKeysTest
import dev.proflyder.home.feature.nodes.model.NodeRecordTest
import dev.proflyder.home.feature.nodes.presentation.ApprovalTextsTest
import dev.proflyder.home.feature.nodes.presentation.EnrolViewModelTest
import dev.proflyder.home.feature.nodes.presentation.MachinesViewModelTest
import dev.proflyder.home.feature.nodes.presentation.NodeRowsTest
import dev.proflyder.home.feature.nodes.presentation.NodeViewModelTest
import dev.proflyder.home.feature.nodes.presentation.NodesFragmentTest
import dev.proflyder.home.feature.nodes.presentation.NodesScreenshotTest
import dev.proflyder.home.feature.nodes.service.EnrolmentServiceTest
import dev.proflyder.home.feature.nodes.service.NodeAccessServiceTest
import dev.proflyder.home.feature.nodes.signal.AgentSignalNotifierTest
import dev.proflyder.home.feature.nodes.tap.AccessPromptsTest
import dev.proflyder.home.feature.nodes.tap.NotificationTapsTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    NodeRecordTest::class,
    InviteTest::class,
    EnrollerTest::class,
    HubNodeGatewayTest::class,
    DataStoreNodeStoreTest::class,
    AndroidNodeKeysTest::class,
    StockAppsTest::class,
    VpnRelayRoutesTest::class,
    AccessSessionsTest::class,
    NodeBoardTest::class,
    NodeAccessServiceTest::class,
    AgentSignalNotifierTest::class,
    NotificationTapsTest::class,
    AccessPromptsTest::class,
    EnrolmentRunTest::class,
    EnrolmentServiceTest::class,
    NodesFeatureEntryTest::class,
    MachinesViewModelTest::class,
    NodeViewModelTest::class,
    EnrolViewModelTest::class,
    NodeRowsTest::class,
    ApprovalTextsTest::class,
    NodesFragmentTest::class,
    NodesScreenshotTest::class,
)
class AllNodesTests
