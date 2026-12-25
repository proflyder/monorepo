package dev.proflyder.home.feature.nodes.model

import dev.proflyder.home.feature.nodes.NodeFixtures
import kotlin.random.Random
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NodeRecordTest {
    @Test
    fun everyMachineHasItsOwnLoopbackHost() {
        val first = NodeFixtures.record().copy(hostNumber = LoopbackPlan.nextHost(null, emptyList()))
        val second = NodeFixtures.record(2).copy(hostNumber = LoopbackPlan.nextHost(null, listOf(first)))

        assertEquals("127.0.0.2", first.loopbackHost)
        assertEquals("127.0.0.3", second.loopbackHost)
        assertTrue(checkNotNull(second.loopback("t3-owner")).address.isLoopbackAddress)
    }

    @Test
    fun theNextHostOnlyGrowsAndTheRangeEnds() {
        val last = NodeFixtures.record().copy(hostNumber = 254)

        assertEquals(9, LoopbackPlan.nextHost(9, emptyList()))
        assertEquals(9, LoopbackPlan.nextHost(9, listOf(NodeFixtures.record())))
        assertEquals(254, LoopbackPlan.host(254))
        assertNull(LoopbackPlan.host(LoopbackPlan.nextHost(9, listOf(last))))
    }

    @Test
    fun portsStayWhenAppsAppearOrLeave() {
        val first = LoopbackPlan.ports(emptyMap(), listOf("t3-owner", "terminal"))
        val later = LoopbackPlan.ports(first, listOf("editor", "t3-owner"))

        assertEquals(mapOf("t3-owner" to 42_100, "terminal" to 42_101), first)
        assertEquals(first + ("editor" to 42_102), later)
    }

    @Test
    fun aRecordWhoseKeyDoesNotMatchItsIdentifierIsUnusable() {
        val record = NodeFixtures.record()

        assertEquals(record.id, record.hubNode()?.id)
        assertNull(record.copy(id = NodeFixtures.nodeId(2)).hubNode())
        assertNull(record.copy(keySha256 = record.keySha256.dropLast(2)).hubNode())
        assertNull(record.copy(keySha256 = "zz" + record.keySha256.drop(2)).hubNode())
        assertNull(record.copy(relay = "no port").hubNode())
        assertNull(record.loopback("unknown"))
        assertNotEquals(record.id, NodeFixtures.nodeId(2))
    }

    @Test
    fun hexKeepsEveryByteAndRefusesOtherText() {
        val random = Random(1)
        repeat(100) {
            val bytes = random.nextBytes(random.nextInt(40))
            assertArrayEquals(bytes, Hex.decode(Hex.encode(bytes)))
        }
        listOf("0", "0G", "AB", "+1", " 1").forEach { assertNull(it, Hex.decode(it)) }
    }
}
