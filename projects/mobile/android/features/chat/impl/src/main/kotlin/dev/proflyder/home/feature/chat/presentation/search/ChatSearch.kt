package dev.proflyder.home.feature.chat.presentation.search

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update

internal data class ChatSearchState(
    val owners: Int = 0,
    val open: Boolean = false,
    val query: String = "",
) {
    val available: Boolean get() = owners > 0
}

internal class ChatSearch {
    private val current = MutableStateFlow(ChatSearchState())

    val state: StateFlow<ChatSearchState> = current.asStateFlow()

    val query: Flow<String> = current.map { it.query }.distinctUntilChanged()

    fun attachOwner() {
        current.update { it.copy(owners = it.owners + 1) }
    }

    fun detachOwner() {
        current.update { ChatSearchState(owners = (it.owners - 1).coerceAtLeast(0)) }
    }

    fun open() {
        current.update { it.copy(open = it.available) }
    }

    fun close() {
        current.update { it.copy(open = false, query = "") }
    }

    fun type(query: String) {
        current.update { state -> state.copy(query = query.takeIf { state.open }.orEmpty()) }
    }
}
