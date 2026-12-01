package dev.proflyder.home.feature.chat.presentation

import android.content.Context
import android.view.LayoutInflater
import android.view.ViewGroup
import android.widget.TextView
import androidx.core.graphics.drawable.toDrawable
import androidx.core.view.updateLayoutParams
import com.google.android.material.R as MaterialR
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.model.ChatHeaderAction
import dev.proflyder.home.core.model.ChatStatusCount
import dev.proflyder.home.core.model.ChatSuggestion
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.chat.impl.R
import dev.proflyder.home.feature.chat.impl.databinding.FragmentChatBinding
import dev.proflyder.home.feature.chat.impl.databinding.ItemChatCommandBinding
import java.time.format.DateTimeFormatter

internal class ChatSessionBar(
    private val binding: FragmentChatBinding,
    private val onAction: (ChatHeaderAction) -> Unit,
) {
    fun render(view: SessionHeaderView?) = with(binding) {
        chatSessionBar.setVisible(view != null)
        chatHeader.background = view?.let { MaterialColors.getColor(root, MaterialR.attr.colorSurface).toDrawable() }
        view ?: return@with
        chatSessionBarAction.setOnClickListener { view.action?.let(onAction) }
        chatSessionBarTitle.text = view.title
        chatSessionBarStatus.text = headerStatus(root.context, view)
        chatSessionBarAction.setVisible(view.action != null)
        chatSessionBarAction.text = view.action?.label
        chatSessionBarAction.isEnabled = view.actionEnabled
    }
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

internal fun headerStatus(context: Context, view: SessionHeaderView): String {
    val parts = listOfNotNull(
        countsText(context, view.counts),
        view.nextRun?.let { runMomentText(context, it) },
        stateText(context, view.state),
    )
    return parts.joinToString(context.getString(R.string.chat_header_separator))
}

private fun countsText(context: Context, counts: List<ChatStatusCount>): String? =
    counts.takeIf { it.isNotEmpty() }?.joinToString(context.getString(R.string.chat_header_separator)) {
        context.getString(R.string.chat_header_count, it.label, it.count)
    }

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
