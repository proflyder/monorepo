package dev.proflyder.home.feature.assistant.presentation

import android.view.LayoutInflater
import android.view.ViewGroup
import dev.proflyder.home.core.designsystem.list.SectionedAdapter
import dev.proflyder.home.core.designsystem.list.applyFullRowRipple
import dev.proflyder.home.core.presentation.KeyedDiff
import dev.proflyder.home.core.ui.AdapterCallback
import dev.proflyder.home.core.ui.BaseListAdapter
import dev.proflyder.home.core.ui.BaseViewHolder
import dev.proflyder.home.core.ui.ViewBinding
import dev.proflyder.home.feature.assistant.impl.databinding.ItemAssistantPanelAssistantsBinding
import dev.proflyder.home.feature.assistant.impl.databinding.ItemAssistantPanelBodyBinding
import dev.proflyder.home.feature.assistant.impl.databinding.ItemAssistantPanelEntryBinding
import dev.proflyder.home.feature.assistant.impl.databinding.ItemAssistantPanelHeaderBinding
import dev.proflyder.home.feature.assistant.impl.databinding.ItemAssistantPanelNoteBinding

private typealias AssistantPanelCallback = AdapterCallback<AssistantPanelRow>

private typealias AssistantPanelHolder = BaseViewHolder<AssistantPanelRow, ViewBinding, AssistantPanelCallback>

private val AssistantPanelDiff = KeyedDiff<AssistantPanelRow>(key = { it.key })

internal class AssistantPanelAdapter(
    callback: AssistantPanelCallback,
) : BaseListAdapter<AssistantPanelRow, ViewBinding, AssistantPanelCallback>(callback, AssistantPanelDiff),
    SectionedAdapter {
    override fun isSectionHeader(position: Int): Boolean =
        getItem(position) !is AssistantPanelRow.Entry

    override fun isStickyHeader(position: Int): Boolean = getItem(position) is AssistantPanelRow.Header

    override fun viewTypeOf(item: AssistantPanelRow): Int = when (item) {
        is AssistantPanelRow.Header -> TYPE_HEADER
        is AssistantPanelRow.Entry -> TYPE_ENTRY
        is AssistantPanelRow.Assistants -> TYPE_ASSISTANTS
        is AssistantPanelRow.Note -> TYPE_NOTE
        is AssistantPanelRow.Body -> TYPE_BODY
    }

    override fun onCreateHolder(inflater: LayoutInflater, parent: ViewGroup, viewType: Int): AssistantPanelHolder =
        when (viewType) {
            TYPE_HEADER -> HeaderHolder(ItemAssistantPanelHeaderBinding.inflate(inflater, parent, false), callback)
            TYPE_NOTE -> NoteHolder(ItemAssistantPanelNoteBinding.inflate(inflater, parent, false), callback)
            TYPE_BODY -> BodyHolder(ItemAssistantPanelBodyBinding.inflate(inflater, parent, false), callback)
            TYPE_ASSISTANTS -> AssistantsHolder(ItemAssistantPanelAssistantsBinding.inflate(inflater, parent, false), callback)
            else -> EntryHolder(ItemAssistantPanelEntryBinding.inflate(inflater, parent, false), callback)
        }

    private class HeaderHolder(private val views: ItemAssistantPanelHeaderBinding, callback: AssistantPanelCallback) :
        AssistantPanelHolder(views, callback) {
        override fun bind(item: AssistantPanelRow) {
            views.assistantPanelHeaderTitle.text = (item as AssistantPanelRow.Header).title
        }
    }

    private class EntryHolder(private val views: ItemAssistantPanelEntryBinding, callback: AssistantPanelCallback) :
        AssistantPanelHolder(views, callback) {
        override fun bind(item: AssistantPanelRow) {
            val entry = item as AssistantPanelRow.Entry
            val row = views.assistantPanelEntryRow
            row.title = entry.title
            row.subtitle = entry.subtitle
            row.value = entry.value
            row.subtitleTone = entry.tone
            row.valueTone = entry.valueTone
            row.chevron = entry.target != null
            row.isClickable = entry.target != null
            row.setOnClickListener(entry.target?.let { { callback.onItemClick(entry) } })
            row.applyFullRowRipple()
        }
    }

    private class AssistantsHolder(private val views: ItemAssistantPanelAssistantsBinding, callback: AssistantPanelCallback) :
        AssistantPanelHolder(views, callback) {
        override fun bind(item: AssistantPanelRow) {
            val tabs = item as AssistantPanelRow.Assistants
            val pills = views.assistantPanelAssistantTabs
            pills.onSelectionRequested = null
            pills.setLabels(tabs.titles)
            pills.select(tabs.selected)
            pills.onSelectionRequested = { callback.onItemClick(tabs.copy(selected = it)) }
        }
    }

    private class NoteHolder(private val views: ItemAssistantPanelNoteBinding, callback: AssistantPanelCallback) :
        AssistantPanelHolder(views, callback) {
        override fun bind(item: AssistantPanelRow) {
            views.assistantPanelNoteText.text = (item as AssistantPanelRow.Note).text
        }
    }

    private class BodyHolder(private val views: ItemAssistantPanelBodyBinding, callback: AssistantPanelCallback) :
        AssistantPanelHolder(views, callback) {
        override fun bind(item: AssistantPanelRow) {
            views.assistantPanelBodyText.text = (item as AssistantPanelRow.Body).text
        }
    }

    private companion object {
        const val TYPE_HEADER = 0
        const val TYPE_ENTRY = 1
        const val TYPE_NOTE = 2
        const val TYPE_BODY = 3
        const val TYPE_ASSISTANTS = 4
    }
}
