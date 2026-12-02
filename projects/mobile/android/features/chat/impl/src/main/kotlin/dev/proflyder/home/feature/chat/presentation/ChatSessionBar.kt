package dev.proflyder.home.feature.chat.presentation

import android.content.Context
import android.util.TypedValue
import android.view.LayoutInflater
import android.view.ViewGroup
import android.widget.TextView
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.core.view.updateLayoutParams
import dev.proflyder.home.core.model.ChatHeaderAction
import dev.proflyder.home.core.model.ChatHeaderActionKind
import dev.proflyder.home.core.model.ChatStatusCount
import dev.proflyder.home.core.model.ChatSuggestion
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.chat.impl.R
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding
import dev.proflyder.home.feature.chat.impl.databinding.ItemChatCommandBinding
import java.time.format.DateTimeFormatter

internal data class SessionToolbar(val header: SessionHeaderView?, val busy: Boolean)

internal class ChatSessionBar(
    private val binding: FragmentChatBinding,
    private val onAction: (ChatHeaderAction) -> Unit,
) {
    fun render(toolbar: SessionToolbar) = with(binding) {
        val view = toolbar.header
        chatSessionStatus.setVisible(view != null && !toolbar.busy)
        chatSessionStatus.text = view?.let { headerStatus(root.context, it, ::shortCountLabel) }
        chatSessionStatus.contentDescription = view?.let { headerStatus(root.context, it) }
        renderAction(view?.takeIf { it.action != null })
    }

    private fun renderAction(view: SessionHeaderView?) = with(binding) {
        chatSessionActionPill.setVisible(view != null)
        val action = view?.action ?: return@with
        val looks = actionLooks(action.kind)
        chatSessionAction.setImageResource(looks.icon)
        chatSessionAction.contentDescription = root.context.getString(looks.description)
        chatSessionAction.isEnabled = view.actionEnabled
        chatSessionAction.imageAlpha = actionAlpha(root.context, view.actionEnabled)
        chatSessionAction.setOnClickListener { onAction(action) }
    }
}

private const val OPAQUE_ALPHA = 255

private fun actionAlpha(context: Context, enabled: Boolean): Int = when (enabled) {
    true -> OPAQUE_ALPHA
    false -> (themeDisabledAlpha(context) * OPAQUE_ALPHA).toInt()
}

private fun themeDisabledAlpha(context: Context): Float =
    TypedValue().takeIf { context.theme.resolveAttribute(android.R.attr.disabledAlpha, it, true) }?.float ?: 1f

internal data class ActionLooks(@param:DrawableRes val icon: Int, @param:StringRes val description: Int)

internal fun actionLooks(kind: ChatHeaderActionKind): ActionLooks = when (kind) {
    ChatHeaderActionKind.SYNC -> ActionLooks(R.drawable.chat_ic_retry, R.string.chat_header_action_sync)
    ChatHeaderActionKind.RUN, ChatHeaderActionKind.OTHER -> ActionLooks(R.drawable.chat_ic_play, R.string.chat_header_action_run)
}

internal class ChatPaletteViews(
    private val binding: FragmentChatBinding,
    private val onPick: (PaletteEntry) -> Unit,
) {
    private val scrim = ChatPaletteScrim(binding)

    fun render(entries: List<PaletteEntry>) = with(binding.chatPalette) {
        binding.chatPalettePanel.setVisible(entries.isNotEmpty())
        scrim.show(entries.isNotEmpty())
        removeAllViews()
        entries.forEach { addView(row(it)) }
        binding.chatPalettePanel.updateLayoutParams { height = panelHeight(entries.size) }
    }

    private fun panelHeight(rows: Int): Int {
        val row = binding.root.resources.getDimensionPixelSize(R.dimen.chat_palette_row_height)
        return when (rows > MAX_VISIBLE_ROWS) {
            true -> (row * MAX_VISIBLE_ROWS).toInt()
            false -> ViewGroup.LayoutParams.WRAP_CONTENT
        }
    }

    private companion object {
        const val MAX_VISIBLE_ROWS = 4.5f
    }

    private fun row(entry: PaletteEntry) = ItemChatCommandBinding.inflate(LayoutInflater.from(binding.root.context), binding.chatPalette, false).apply {
        chatCommandTitle.text = entry.title
        chatCommandDetail.text = paletteDetail(root.context, entry)
        root.setOnClickListener { onPick(entry) }
    }.root
}

internal fun suggestionPill(inflater: LayoutInflater, parent: ViewGroup, suggestion: ChatSuggestion, onTap: (ChatSuggestion) -> Unit): TextView =
    (inflater.inflate(R.layout.item_chat_pill, parent, false) as TextView).apply {
        text = suggestion.label
        setOnClickListener { onTap(suggestion) }
    }

internal fun paletteDetail(context: Context, entry: PaletteEntry): String =
    entry.nextRun?.let { context.getString(R.string.chat_palette_detail, entry.detail, runMomentText(context, it)) } ?: entry.detail

internal fun headerStatus(
    context: Context,
    view: SessionHeaderView,
    label: (Context, ChatStatusCount) -> String = { _, count -> count.label },
): String {
    val parts = listOfNotNull(
        stateText(context, view.state),
        countsText(context, view.counts, label),
        view.nextRun?.let { runMomentText(context, it) },
    )
    return parts.joinToString(context.getString(R.string.chat_header_separator))
}

private fun countsText(context: Context, counts: List<ChatStatusCount>, label: (Context, ChatStatusCount) -> String): String? =
    counts.takeIf { it.isNotEmpty() }?.joinToString(context.getString(R.string.chat_header_separator)) {
        context.getString(R.string.chat_header_count, label(context, it), it.count)
    }

private val SHORT_COUNT_LABELS = mapOf(
    "waiting_me" to R.string.chat_header_count_waiting_me,
    "waiting_others" to R.string.chat_header_count_waiting_others,
    "in_progress" to R.string.chat_header_count_in_progress,
)

internal fun shortCountLabel(context: Context, count: ChatStatusCount): String =
    SHORT_COUNT_LABELS[count.status]?.let(context::getString) ?: count.label

private fun stateText(context: Context, state: HeaderState): String? = when (state) {
    HeaderState.Idle -> null
    HeaderState.Running -> context.getString(R.string.chat_header_running)
    is HeaderState.Failed -> context.getString(R.string.chat_header_failed, state.error)
}

private val TIME = DateTimeFormatter.ofPattern("HH:mm")
private val DATE = DateTimeFormatter.ofPattern("d MMM")

internal fun runMomentText(context: Context, moment: RunMoment): String {
    val time = moment.time.format(TIME)
    return when (moment) {
        is RunMoment.Today -> context.getString(R.string.chat_header_next_today, time)
        is RunMoment.Tomorrow -> context.getString(R.string.chat_header_next_tomorrow, time)
        is RunMoment.Later -> context.getString(R.string.chat_header_next_later, moment.date.format(DATE), time)
    }
}
