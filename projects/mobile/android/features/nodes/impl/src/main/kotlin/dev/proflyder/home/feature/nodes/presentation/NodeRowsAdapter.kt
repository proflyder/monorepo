package dev.proflyder.home.feature.nodes.presentation

import android.view.LayoutInflater
import android.view.ViewGroup
import com.google.android.material.button.MaterialButton
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.designsystem.list.SectionedAdapter
import dev.proflyder.home.core.designsystem.list.applyFullRowRipple
import dev.proflyder.home.core.designsystem.setLoading
import dev.proflyder.home.core.presentation.KeyedDiff
import dev.proflyder.home.core.ui.BaseAdapterCallback
import dev.proflyder.home.core.ui.BaseListAdapter
import dev.proflyder.home.core.ui.BaseViewHolder
import dev.proflyder.home.core.ui.ViewBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeButtonMainBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeButtonRemoveBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeButtonSideBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeChoiceBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeEntryBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeNoteBinding
import dev.proflyder.home.feature.nodes.impl.databinding.ItemNodeSectionBinding

private typealias RowCallback<I> = BaseAdapterCallback<NodeRow<I>>

private typealias RowHolder<I> = BaseViewHolder<NodeRow<I>, ViewBinding, RowCallback<I>>

internal class NodeRowsAdapter<I : Any>(private val dispatch: (I) -> Unit) :
    BaseListAdapter<NodeRow<I>, ViewBinding, RowCallback<I>>(BaseAdapterCallback(), KeyedDiff(key = { it.key })),
    SectionedAdapter {
    override fun isSectionHeader(position: Int): Boolean = getItem(position) !is NodeRow.Entry

    override fun isStickyHeader(position: Int): Boolean = false

    override fun viewTypeOf(item: NodeRow<I>): Int = when (item) {
        is NodeRow.Section -> TYPE_SECTION
        is NodeRow.Note -> TYPE_NOTE
        is NodeRow.Entry -> TYPE_ENTRY
        is NodeRow.Choice -> TYPE_CHOICE
        is NodeRow.Button -> TYPE_BUTTON + item.kind.ordinal
    }

    override fun onCreateHolder(inflater: LayoutInflater, parent: ViewGroup, viewType: Int): RowHolder<I> = when (viewType) {
        TYPE_SECTION -> SectionHolder(ItemNodeSectionBinding.inflate(inflater, parent, false))
        TYPE_NOTE -> NoteHolder(ItemNodeNoteBinding.inflate(inflater, parent, false))
        TYPE_ENTRY -> EntryHolder(ItemNodeEntryBinding.inflate(inflater, parent, false))
        TYPE_CHOICE -> ChoiceHolder(ItemNodeChoiceBinding.inflate(inflater, parent, false))
        else -> buttonHolder(ButtonKind.entries[viewType - TYPE_BUTTON], inflater, parent)
    }

    private fun buttonHolder(kind: ButtonKind, inflater: LayoutInflater, parent: ViewGroup): RowHolder<I> = when (kind) {
        ButtonKind.MAIN -> ItemNodeButtonMainBinding.inflate(inflater, parent, false).let { ButtonHolder(it, it.nodeButtonMain) }
        ButtonKind.SIDE -> ItemNodeButtonSideBinding.inflate(inflater, parent, false).let { ButtonHolder(it, it.nodeButtonSide) }
        ButtonKind.REMOVE -> ItemNodeButtonRemoveBinding.inflate(inflater, parent, false).let { ButtonHolder(it, it.nodeButtonRemove) }
    }

    private inner class SectionHolder(private val views: ItemNodeSectionBinding) : RowHolder<I>(views, callback) {
        override fun bind(item: NodeRow<I>) {
            views.nodeSectionTitle.text = (item as NodeRow.Section).title
        }
    }

    private inner class NoteHolder(private val views: ItemNodeNoteBinding) : RowHolder<I>(views, callback) {
        override fun bind(item: NodeRow<I>) {
            val note = item as NodeRow.Note
            views.nodeNoteText.text = note.text
            views.nodeNoteText.setTextColor(MaterialColors.getColor(views.nodeNoteText, note.tone.attr))
        }
    }

    private inner class EntryHolder(private val views: ItemNodeEntryBinding) : RowHolder<I>(views, callback) {
        override fun bind(item: NodeRow<I>) {
            val entry = item as NodeRow.Entry<I>
            views.nodeEntryRow.title = entry.title
            views.nodeEntryRow.subtitle = entry.subtitle
            views.nodeEntryRow.value = entry.value
            views.nodeEntryRow.subtitleTone = entry.subtitleTone
            views.nodeEntryRow.valueTone = entry.valueTone
            views.nodeEntryRow.chevron = entry.hasChevron
            bindClick(entry.intent)
        }

        private fun bindClick(intent: I?) {
            views.nodeEntryRow.setOnClickListener { intent?.let(dispatch) }
            views.nodeEntryRow.isClickable = intent != null
            views.nodeEntryRow.isFocusable = intent != null
            views.nodeEntryRow.applyFullRowRipple()
        }
    }

    private inner class ChoiceHolder(private val views: ItemNodeChoiceBinding) : RowHolder<I>(views, callback) {
        private var labels: List<String> = emptyList()

        override fun bind(item: NodeRow<I>) {
            val choice = item as NodeRow.Choice<I>
            val shown = choice.options.map { it.label }
            if (labels != shown) views.nodeChoicePills.setLabels(shown)
            labels = shown
            views.nodeChoicePills.select(choice.selected)
            views.nodeChoicePills.onSelectionRequested = { choice.options.getOrNull(it)?.let { option -> dispatch(option.intent) } }
        }
    }

    private inner class ButtonHolder(views: ViewBinding, private val button: MaterialButton) : RowHolder<I>(views, callback) {
        override fun bind(item: NodeRow<I>) {
            val row = item as NodeRow.Button<I>
            button.setLoading(false)
            button.text = row.text
            button.isEnabled = row.isEnabled
            button.setOnClickListener { dispatch(row.intent) }
            button.setLoading(row.isBusy)
        }
    }

    private companion object {
        const val TYPE_SECTION = 0
        const val TYPE_NOTE = 1
        const val TYPE_ENTRY = 2
        const val TYPE_CHOICE = 3
        const val TYPE_BUTTON = 4
    }
}
