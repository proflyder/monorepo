package dev.proflyder.home.feature.nodes

import dev.proflyder.home.feature.nodes.model.Hex
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

internal object ContractFixtures {
    private val contract = Json.parseToJsonElement(File("solutions/agent-hub/testdata/contract/hub-v2.json").readText()).jsonObject

    val nodeId: String = key("node", "id")

    val rejectedInvites: List<String>
        get() = section("enrolment").getValue("rejected_invites").jsonArray.map { it.jsonPrimitive.content }

    val rejectedStatements: Map<String, ByteArray>
        get() = contract.getValue("rejected_statements").jsonArray.map { it.jsonObject }
            .associate { it.text("name") to bytes(it.text("payload")) }

    fun enrolment(name: String): String = section("enrolment").text(name)

    fun statement(name: String): String = section("statement").text(name)

    fun key(owner: String, field: String): String = section("keys").getValue(owner).jsonObject.text(field)

    fun bytes(hex: String): ByteArray = checkNotNull(Hex.decode(hex))

    private fun section(name: String): JsonObject = contract.getValue(name).jsonObject

    private fun JsonObject.text(name: String): String = getValue(name).jsonPrimitive.content
}
