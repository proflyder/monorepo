package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.designsystem.Tone

internal enum class ButtonKind {
    MAIN,
    SIDE,
    REMOVE,
}

internal data class ChoiceOption<out I : Any>(val label: String, val intent: I)

internal sealed interface NodeRow<out I : Any> {
    val key: String

    data class Section(override val key: String, val title: String) : NodeRow<Nothing>

    data class Note(override val key: String, val text: String, val tone: Tone = Tone.NEUTRAL) : NodeRow<Nothing>

    data class Entry<out I : Any>(
        override val key: String,
        val title: String,
        val subtitle: String? = null,
        val value: String? = null,
        val subtitleTone: Tone = Tone.NEUTRAL,
        val valueTone: Tone = Tone.NEUTRAL,
        val intent: I? = null,
        val hasChevron: Boolean = false,
    ) : NodeRow<I>

    data class Choice<out I : Any>(
        override val key: String,
        val options: List<ChoiceOption<I>>,
        val selected: Int,
    ) : NodeRow<I>

    data class Button<out I : Any>(
        override val key: String,
        val text: String,
        val kind: ButtonKind,
        val intent: I,
        val isBusy: Boolean = false,
        val isEnabled: Boolean = true,
    ) : NodeRow<I>
}
