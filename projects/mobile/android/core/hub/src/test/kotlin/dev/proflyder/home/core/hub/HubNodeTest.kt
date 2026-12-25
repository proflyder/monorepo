package dev.proflyder.home.core.hub

import agenthub.protocol.KeyIds
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HubNodeTest {
    @Test
    fun relayAddressesHaveAHostAndAPort() {
        assertEquals(RelayAddress("192.0.2.10", 7443), RelayAddress.parse("192.0.2.10:7443"))
        assertEquals(RelayAddress("relay.example", 1), RelayAddress.parse("relay.example:1"))
        assertEquals(RelayAddress(IPV6, 65535), RelayAddress.parse(bracketed(IPV6, 65535)))
    }

    @Test
    fun anAddressWithoutAHostOrWithABadPortIsRefused() {
        val rejected = listOf("", "relay", ":7443", "relay:", "relay:0", "relay:65536", "relay:x", "$IPV6:7443", bracketed("", 1))

        rejected.forEach { assertNull(it, RelayAddress.parse(it)) }
    }

    @Test
    fun onlyTheEnrolledKeyMatches() {
        val key = TestKeys.identity().publicKeySpki
        val node = HubNode(RelayAddress("relay.example", 1), KeyIds.digest(key))

        assertTrue(node.isKey(key))
        assertFalse(node.isKey(TestKeys.identity().publicKeySpki))
        assertFalse(node.isKey(byteArrayOf()))
        assertEquals("${node.id}.hub.internal", node.serverName)
    }

    private fun bracketed(host: String, port: Int) = "[$host]:$port"

    private companion object {
        const val IPV6 = "2001:db8::1"
    }
}
