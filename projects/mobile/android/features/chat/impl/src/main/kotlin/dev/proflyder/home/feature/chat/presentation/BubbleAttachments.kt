package dev.proflyder.home.feature.chat.presentation

import android.graphics.Outline
import android.view.LayoutInflater
import android.view.View
import android.view.ViewOutlineProvider
import android.widget.ImageView
import android.widget.LinearLayout
import androidx.core.view.updateLayoutParams
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.feature.chat.impl.R
import dev.proflyder.home.feature.chat.impl.databinding.ItemChatBubbleFileBinding
import dev.proflyder.home.feature.chat.impl.databinding.ItemChatBubbleImageBinding

internal class BubbleImages(
    private val container: LinearLayout,
    private val callback: ChatAdapterCallbacks,
    private val openMenu: () -> Boolean,
) {
    private val inflater = LayoutInflater.from(container.context)
    private var shown: Map<String, ImageView> = emptyMap()

    fun bind(images: List<BubbleMedia>) {
        container.setVisible(images.isNotEmpty())
        val complete = shown.values.all { it.drawable != null }
        if (complete && shown.keys.toList() == images.map { it.key }) return
        container.removeAllViews()
        val height = if (images.size == 1) R.dimen.chat_image_height else R.dimen.chat_image_grid_height
        shown = images.chunked(COLUMNS).flatMap { addRow(it, container.resources.getDimensionPixelSize(height)) }.toMap()
    }

    private fun addRow(images: List<BubbleMedia>, height: Int): List<Pair<String, ImageView>> {
        val row = LinearLayout(container.context)
        container.addView(row, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
        return images.map { it.key to addImage(row, it, height) }
    }

    private fun addImage(row: LinearLayout, media: BubbleMedia, height: Int): ImageView {
        val view = ItemChatBubbleImageBinding.inflate(inflater, row, true).root
        view.updateLayoutParams { this.height = height }
        view.outlineProvider = RoundedOutline(view.resources.getDimension(R.dimen.chat_image_radius))
        view.clipToOutline = true
        view.setOnClickListener { callback.onImage(media) }
        view.setOnLongClickListener { openMenu() }
        callback.bindImage(media, view)
        return view
    }

    private companion object {
        const val COLUMNS = 2
    }
}

internal class BubbleFiles(private val container: LinearLayout) {
    private val inflater = LayoutInflater.from(container.context)

    fun bind(files: List<BubbleMedia>) {
        container.setVisible(files.isNotEmpty())
        container.removeAllViews()
        files.forEach { ItemChatBubbleFileBinding.inflate(inflater, container, true).chatFileName.text = fileLabel(container.context, it) }
    }
}

private class RoundedOutline(private val radius: Float) : ViewOutlineProvider() {
    override fun getOutline(view: View, outline: Outline) {
        outline.setRoundRect(0, 0, view.width, view.height, radius)
    }
}
