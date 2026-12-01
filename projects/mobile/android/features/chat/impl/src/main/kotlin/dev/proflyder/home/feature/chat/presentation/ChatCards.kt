package dev.proflyder.home.feature.chat.presentation

import android.content.Context
import dev.proflyder.home.core.model.ChatActionStyle
import dev.proflyder.home.core.model.ChatCard
import dev.proflyder.home.core.model.ChatCardState
import dev.proflyder.home.feature.chat.impl.R
import com.google.android.material.R as MaterialR

internal fun cardLinks(card: ChatCard): String? =
    card.links.takeIf { it.isNotEmpty() }?.joinToString(LINK_SEPARATOR) { "[${it.label}](${it.url})" }

internal fun cardStateText(context: Context, card: ChatCard): String? =
    card.stateNote ?: cardStateLabel(card.state)?.let(context::getString)

internal fun cardStateLabel(state: ChatCardState): Int? = when (state) {
    ChatCardState.OPEN -> null
    ChatCardState.DONE -> R.string.chat_card_done
    ChatCardState.EXPIRED -> R.string.chat_card_expired
}

internal fun actionColor(style: ChatActionStyle): Int = when (style) {
    ChatActionStyle.PRIMARY -> androidx.appcompat.R.attr.colorPrimary
    ChatActionStyle.DANGER -> androidx.appcompat.R.attr.colorError
    ChatActionStyle.SECONDARY -> MaterialR.attr.colorOnSurfaceVariant
}

internal fun cardStroke(card: ChatItem.Card): Int = when {
    card.pending -> androidx.appcompat.R.attr.colorPrimary
    card.card.open -> MaterialR.attr.colorOutlineVariant
    else -> MaterialR.attr.colorSurfaceContainerHighest
}

private const val LINK_SEPARATOR = " · "
