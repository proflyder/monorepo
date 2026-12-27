package agenthub.protocol

import agenthub.proto.channel.v1.ChallengeRequest
import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.SignedEnvelope
import agenthub.proto.common.v1.VersionRange
import agenthub.proto.tunnel.v1.NodeFrame
import agenthub.proto.tunnel.v1.RelayFrame
import java.io.File
import java.security.KeyFactory
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ContractTest {
    private val contract = Json.parseToJsonElement(
        File("solutions/agent-hub/testdata/contract/hub-v2.json").readText(),
    ).jsonObject

    private val parsers = mapOf(
        "ClientFrame" to ClientFrame.parser(),
        "GuardFrame" to GuardFrame.parser(),
        "NodeFrame" to NodeFrame.parser(),
        "RelayFrame" to RelayFrame.parser(),
    )

    @Test
    fun `constants match the Rust side`() {
        val constants = contract.section("constants")
        assertEquals(constants.text("channel_alpn"), HubContract.CHANNEL_ALPN)
        assertEquals(constants.text("server_name_suffix"), HubContract.SERVER_NAME_SUFFIX)
        assertEquals(constants.text("channel_exporter_label"), HubContract.CHANNEL_EXPORTER_LABEL)
        assertEquals(constants.text("grant_payload_type"), HubContract.GRANT_PAYLOAD_TYPE)
        assertEquals(constants.text("max_frame_bytes"), "${HubContract.MAX_FRAME_BYTES}")
        assertEquals(constants.text("max_grant_seconds"), "${HubContract.MAX_GRANT_SECONDS}")
    }

    @Test
    fun `key identifiers match`() {
        contract.section("keys").values.map { it.jsonObject }.forEach { key ->
            val digest = KeyIds.digest(key.bytes("spki"))
            assertArrayEquals(key.bytes("sha256"), digest)
            assertEquals(key.text("id"), KeyIds.fromDigest(digest))
        }
    }

    @Test
    fun `enrolment values match and damaged invites are refused`() {
        val enrolment = contract.section("enrolment")
        val invite = Enrolment.parseInvite(enrolment.text("invite"))
        assertEquals(enrolment.text("relay_address"), invite.relayAddress)
        assertArrayEquals(enrolment.bytes("secret"), invite.secret.toByteArray())
        assertArrayEquals(
            enrolment.bytes("attestation_challenge"),
            Enrolment.attestationChallenge(invite.secret.toByteArray()),
        )
        val (node, channel, approval) = listOf("node", "channel", "approval").map(::spki)
        val nonce = enrolment.bytes("nonce")
        val keys = EnrolmentKeys(node, channel, approval)
        assertArrayEquals(enrolment.bytes("commitment"), keys.commitment())
        assertEquals(enrolment.text("code"), keys.confirmationCode(nonce))
        assertRefused("short nonce") { keys.confirmationCode(nonce.copyOf(1)) }
        val bare = EnrolmentKeys(node, channel, null)
        assertArrayEquals(enrolment.bytes("commitment_without_approval"), bare.commitment())
        assertEquals(enrolment.text("code_without_approval_key"), bare.confirmationCode(nonce))
        enrolment.getValue("rejected_invites").jsonArray.forEach {
            assertRefused(it.jsonPrimitive.content) { Enrolment.parseInvite(it.jsonPrimitive.content) }
        }
    }

    @Test
    fun `the statement decodes and only the requested one is signed`() {
        listOf("statement", "lasting_statement").map(contract::section).forEach(::assertSignsOnlyWhatWasAsked)
    }

    private fun assertSignsOnlyWhatWasAsked(expected: JsonObject) {
        val payload = expected.bytes("payload")
        val statement = GrantStatements.decode(payload)
        assertArrayEquals(expected.bytes("signed_bytes"), GrantStatements.signedBytes(payload))
        val request = ChallengeRequest.newBuilder()
            .setAction(GrantAction.GRANT_ACTION_OPEN)
            .setTargetClientId(expected.text("target_client_id"))
            .setAppId(expected.text("app_id"))
            .setDurationS(expected.text("duration_s").toInt())
            .setUntilRevoked(expected.text("until_revoked").toBoolean())
            .build()
        val check = { asked: ChallengeRequest, exporter: ByteArray ->
            GrantStatements.requireAnswer(
                statement,
                asked,
                expected.text("node_id"),
                expected.text("client_id"),
                exporter,
            )
        }
        val exporter = expected.bytes("tls_exporter")
        check(request, exporter)
        assertRefused("duration") { check(request.toBuilder().setDurationS(1).build(), exporter) }
        assertRefused("term") {
            check(request.toBuilder().setUntilRevoked(!request.untilRevoked).build(), exporter)
        }
        assertRefused("application") { check(request.toBuilder().setAppId("x").build(), exporter) }
        assertRefused("connection") { check(request, ByteArray(HubContract.EXPORTER_BYTES)) }
    }

    @Test
    fun `statements that cannot be shown in full are refused`() {
        contract.cases("rejected_statements").forEach { case ->
            assertRefused(case.text("name")) { GrantStatements.decode(case.bytes("payload")) }
        }
    }

    @Test
    fun `an ECDSA approval verifies over the Kotlin encoding`() {
        val case = contract.cases("envelopes").first { it.text("name") == "ecdsa" }
        val envelope = SignedEnvelope.parseFrom(case.bytes("envelope"))
        val key = KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(spki("approval")))
        val verifier = Signature.getInstance("SHA256withECDSA")
        verifier.initVerify(key)
        verifier.update(GrantStatements.signedBytes(envelope.payload.toByteArray()))
        assertTrue(verifier.verify(envelope.ecdsaP256Der.toByteArray()))
    }

    @Test
    fun `frames round trip and bad ones are refused for the recorded reason`() {
        contract.cases("frames").forEach { case ->
            val frame = case.bytes("frame")
            val message = HubFrames.decode(parsers.getValue(case.text("message")), frame)
            assertArrayEquals(case.text("name"), frame, HubFrames.encode(message))
        }
        contract.cases("rejected_frames").forEach { case ->
            val violation = assertRefused(case.text("name")) {
                HubFrames.decode(ClientFrame.parser(), case.bytes("frame"))
            }
            val reason = violation.reason.name.replace("_", "")
            assertEquals(case.text("error").uppercase(), reason)
        }
    }

    @Test
    fun `version ranges negotiate as recorded`() {
        contract.cases("versions").forEach { case ->
            val negotiate = { Versions.negotiate(case.range("ours"), case.range("theirs")) }
            if (case.getValue("version") is JsonNull) {
                assertRefused(case.toString()) { negotiate() }
            } else {
                assertEquals(case.getValue("version").jsonPrimitive.int, negotiate())
            }
        }
    }

    private fun spki(name: String): ByteArray =
        contract.section("keys").section(name).bytes("spki")

    private fun assertRefused(name: String, block: () -> Any): ContractViolation =
        assertThrows(name, ContractViolation::class.java) { block() }
}

private fun JsonObject.section(name: String): JsonObject = getValue(name).jsonObject

private fun JsonObject.cases(name: String): List<JsonObject> =
    getValue(name).jsonArray.map(JsonElement::jsonObject).also { assertTrue(it.isNotEmpty()) }

private fun JsonObject.text(name: String): String = getValue(name).jsonPrimitive.content

private fun JsonObject.bytes(name: String): ByteArray =
    text(name).chunked(2).map { it.toInt(16).toByte() }.toByteArray()

private fun JsonObject.range(name: String): VersionRange {
    val (min, max) = getValue(name).jsonArray.map { it.jsonPrimitive.int }
    return VersionRange.newBuilder().setMin(min).setMax(max).build()
}
