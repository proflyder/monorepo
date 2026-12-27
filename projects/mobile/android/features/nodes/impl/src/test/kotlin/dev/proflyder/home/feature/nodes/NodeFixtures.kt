package dev.proflyder.home.feature.nodes

import agenthub.proto.channel.v1.Role
import agenthub.protocol.KeyIds
import dev.proflyder.home.core.hub.ChannelIdentity
import dev.proflyder.home.core.testing.TestFixtures
import dev.proflyder.home.feature.nodes.access.NodeLive
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.model.Hex
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord
import java.security.KeyPairGenerator
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec

internal object NodeFixtures {
    const val HOUR = 3_600
    const val SECOND_NANOS = 1_000_000_000L
    const val ASSISTANT_APP_ID = "t3-assistant"
    const val ASSISTANT_ID = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"

    val identity = ChannelIdentity(certificate(), keyPair().private)
    val clientId: String = KeyIds.fromDigest(KeyIds.digest(identity.publicKeySpki))

    fun keyPair(): java.security.KeyPair = KeyPairGenerator.getInstance("EC").run {
        initialize(ECGenParameterSpec("secp256r1"))
        generateKeyPair()
    }

    fun nodeKey(number: Int = 1): ByteArray = ByteArray(32) { number.toByte() }

    fun nodeId(number: Int = 1): String = KeyIds.fromDigest(KeyIds.digest(nodeKey(number)))

    fun record(number: Int = 1, name: String = "studio", ports: Map<String, Int> = mapOf(T3_APP_ID to 42_100)) = NodeRecord(
        id = nodeId(number),
        keySha256 = Hex.encode(KeyIds.digest(nodeKey(number))),
        relay = "192.0.2.10:7443",
        name = name,
        clientId = clientId,
        role = Role.ROLE_OWNER.name,
        ports = ports,
        hostNumber = number + 1,
        channelAlias = "nodes.channel.$number",
        approvalAlias = "nodes.approval.$number",
    )

    fun reading(
        name: String = "studio",
        apps: List<NodeApp> = listOf(NodeApp(T3_APP_ID, isRunning = true, maxSeconds = 8 * HOUR)),
        grants: List<NodeGrant> = emptyList(),
        isLocked: Boolean = false,
    ) = NodeReading(name, isLocked, Role.ROLE_OWNER, apps, grants, "1.0", listOf(assistantApp()))

    fun assistantApp() = NodeApp(ASSISTANT_APP_ID, isRunning = false, maxSeconds = 0, isUntilRevoked = true)

    fun grant(seconds: Int = HOUR, client: String = clientId, app: String = T3_APP_ID, role: Role = Role.ROLE_OWNER) =
        NodeGrant(client, app, role, seconds * SECOND_NANOS)

    fun assistantGrant() = NodeGrant(ASSISTANT_ID, ASSISTANT_APP_ID, Role.ROLE_ASSISTANT, deadlineNanos = 0, isUntilRevoked = true)

    fun snapshot(live: NodeLive = NodeLive(reading = reading()), record: NodeRecord = record()) = NodeSnapshot(record, live)

    private fun certificate(): X509Certificate = CertificateFactory.getInstance("X.509")
        .generateCertificate(TestFixtures.read("channel_certificate.pem").byteInputStream()) as X509Certificate
}
