package dev.proflyder.home.feature.nodes

import dev.proflyder.home.core.navigation.RoutePath
import dev.proflyder.home.feature.nodes.presentation.EnrolFragment
import dev.proflyder.home.feature.nodes.presentation.MachinesFragment
import dev.proflyder.home.feature.nodes.presentation.NodeFragment
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NodesFeatureEntryTest {
    private val entry = NodesFeatureEntry()

    @Test
    fun everyRouteOpensItsScreen() {
        assertTrue(fragment(NodesRoutes.MACHINES) is MachinesFragment)
        assertTrue(fragment(NodesRoutes.ENROL) is EnrolFragment)
        assertTrue(fragment(NodesRoutes.node(NodeFixtures.nodeId())) is NodeFragment)
        assertFalse(entry.isTab)
    }

    @Test
    fun aRouteWithoutAValidMachineIdentifierIsUnknown() {
        assertEquals(NodeFixtures.nodeId(), (destination(NodesRoutes.node(NodeFixtures.nodeId())) as NodeDestination).nodeId)
        listOf("", "short", "A".repeat(32), "../../secrets").forEach { assertNull(it, destination(NodesRoutes.node(it))) }
    }

    private fun destination(route: String) = RoutePath.of(route)?.let(entry::parse)

    private fun fragment(route: String) = entry.createFragment(checkNotNull(destination(route)))
}
