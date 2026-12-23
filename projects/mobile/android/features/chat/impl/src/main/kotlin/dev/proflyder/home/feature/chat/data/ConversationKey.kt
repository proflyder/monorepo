package dev.proflyder.home.feature.chat.data

import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.ChatClients
import java.util.concurrent.ConcurrentHashMap

internal data class ConversationKey(val instance: String?, val sessionId: String)

internal class InstanceClients(private val selected: ChatClient, private val clients: ChatClients) {
    private val bound = ConcurrentHashMap<String, ChatClient>()

    fun of(instance: String?): ChatClient = if (instance == null) selected else bound.getOrPut(instance) { clients.forInstance(instance) }
}
