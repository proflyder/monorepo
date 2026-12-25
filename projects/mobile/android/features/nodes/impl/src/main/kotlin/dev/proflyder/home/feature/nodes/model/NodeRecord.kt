package dev.proflyder.home.feature.nodes.model

import agenthub.proto.channel.v1.Role
import agenthub.protocol.HubContract
import dev.proflyder.home.core.hub.HubNode
import dev.proflyder.home.core.hub.RelayAddress
import java.net.InetAddress
import java.net.InetSocketAddress
import kotlinx.serialization.Serializable

@Serializable
internal data class NodeRecord(
    val id: String,
    val keySha256: String,
    val relay: String,
    val name: String,
    val clientId: String,
    val role: String,
    val ports: Map<String, Int>,
    val hostNumber: Int,
    val channelAlias: String,
    val approvalAlias: String,
    val seenAtMillis: Long = 0,
) {
    val storedRole: Role get() = Role.entries.firstOrNull { it.name == role } ?: Role.ROLE_UNSPECIFIED

    val isOwner: Boolean get() = role == Role.ROLE_OWNER.name

    val loopbackHost: String get() = "127.0.0.$hostNumber"

    val aliases: Set<String> get() = setOf(channelAlias, approvalAlias)

    fun loopback(appId: String): InetSocketAddress? =
        ports[appId]?.let { InetSocketAddress(InetAddress.getByName(loopbackHost), it) }

    fun hubNode(): HubNode? {
        val address = RelayAddress.parse(relay) ?: return null
        val pin = Hex.decode(keySha256)?.takeIf { it.size == HubContract.DIGEST_BYTES } ?: return null
        return HubNode(address, pin).takeIf { it.id == id }
    }
}

internal object LoopbackPlan {
    private val HOSTS = 2..254
    private const val FIRST_PORT = 42_100

    fun host(next: Int): Int? = next.takeIf { it in HOSTS }

    fun nextHost(saved: Int?, records: List<NodeRecord>): Int =
        maxOf(HOSTS.first, saved ?: 0, records.maxOfOrNull { it.hostNumber + 1 } ?: 0)

    fun ports(current: Map<String, Int>, appIds: List<String>): Map<String, Int> =
        appIds.fold(current) { ports, appId -> if (appId in ports) ports else ports + (appId to freePort(ports)) }

    private fun freePort(ports: Map<String, Int>): Int =
        generateSequence(FIRST_PORT) { it + 1 }.first { it !in ports.values }
}

internal object Hex {
    private const val RADIX = 16
    private const val DIGITS_PER_BYTE = 2
    private val PATTERN = Regex("([0-9a-f]{2})*")

    fun encode(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }

    fun decode(text: String): ByteArray? {
        if (!PATTERN.matches(text)) return null
        return text.chunked(DIGITS_PER_BYTE).map { it.toInt(RADIX).toByte() }.toByteArray()
    }
}
