package dev.proflyder.home.feature.assistant.presentation

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.navigation.Destination

internal sealed interface AssistantPanelRow {
    val key: String

    data class Header(override val key: String, val title: String) : AssistantPanelRow

    data class Entry(
        override val key: String,
        val title: String,
        val subtitle: String = "",
        val value: String = "",
        val tone: Tone = Tone.NEUTRAL,
        val valueTone: Tone = Tone.NEUTRAL,
        val target: Destination? = null,
    ) : AssistantPanelRow

    data class Assistants(override val key: String, val ids: List<String>, val titles: List<String>, val selected: Int) : AssistantPanelRow

    data class Note(override val key: String, val text: String) : AssistantPanelRow

    data class Body(override val key: String, val text: String) : AssistantPanelRow
}
