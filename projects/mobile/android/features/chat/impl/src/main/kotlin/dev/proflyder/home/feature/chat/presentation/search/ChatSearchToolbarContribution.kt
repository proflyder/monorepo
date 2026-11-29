package dev.proflyder.home.feature.chat.presentation.search

import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.appcompat.app.AppCompatActivity
import android.app.Activity
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.core.view.isVisible
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.navigation.ToolbarContribution
import dev.proflyder.home.core.navigation.ToolbarSlots
import dev.proflyder.home.core.presentation.TextBinder
import dev.proflyder.home.feature.chat.data.ChatComponents
import dev.proflyder.home.feature.chat.impl.databinding.ChatToolbarSearchButtonBinding
import dev.proflyder.home.feature.chat.impl.databinding.ChatToolbarSearchFieldBinding
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

@ContributesIntoSet(AppScope::class, binding = binding<ToolbarContribution>())
@Inject
class ChatSearchToolbarContribution(
    private val components: ChatComponents,
) : ToolbarContribution {
    override val order: Int = 5

    override val module: AppModule = AppModule.CHAT

    override fun attach(activity: AppCompatActivity, slots: ToolbarSlots, navigator: Navigator) {
        val search = components.search
        val inflater = LayoutInflater.from(activity)
        val button = ChatToolbarSearchButtonBinding.inflate(inflater, slots.end, false)
        val field = ChatToolbarSearchFieldBinding.inflate(inflater, slots.start, false)
        slots.end.addView(button.root, 0)
        slots.start.addView(field.root)
        val toolbar = ToolbarSearchView(slots, button, field)
        button.chatToolbarSearchOpen.setOnClickListener { search.open() }
        field.chatToolbarSearchClose.setOnClickListener { search.close() }
        field.chatToolbarSearchInput.setOnEditorActionListener { view, action, _ -> action == EditorInfo.IME_ACTION_SEARCH && view.hideKeyboard() }
        val text = TextBinder(field.chatToolbarSearchInput, search::type)
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                combine(search.state, navigator.chrome) { state, chrome ->
                    ToolbarSearchLook(state.available && !chrome.overlay, state.open, state.query)
                }.collect { look ->
                    text.render(look.query)
                    toolbar.render(look)
                }
            }
        }
    }
}

internal data class ToolbarSearchLook(val available: Boolean, val open: Boolean, val query: String) {
    val showsField: Boolean get() = available && open

    val showsButton: Boolean get() = available && !open
}

internal class ToolbarSearchView(
    private val slots: ToolbarSlots,
    private val button: ChatToolbarSearchButtonBinding,
    private val field: ChatToolbarSearchFieldBinding,
) {
    private var focused = false

    fun render(look: ToolbarSearchLook) {
        button.root.isVisible = look.showsButton
        field.root.isVisible = look.showsField
        slots.title.isVisible = !look.showsField
        stretch(look.showsField)
        focus(look.showsField)
    }

    private fun stretch(wide: Boolean) {
        val width = if (wide) ViewGroup.LayoutParams.MATCH_PARENT else ViewGroup.LayoutParams.WRAP_CONTENT
        val params = slots.start.layoutParams
        if (params.width == width) return
        params.width = width
        slots.start.layoutParams = params
    }

    private fun focus(open: Boolean) {
        if (focused == open) return
        focused = open
        val input = field.chatToolbarSearchInput
        if (open) input.showKeyboard() else input.hideKeyboard()
    }
}

private fun View.showKeyboard() {
    requestFocus()
    windowController()?.show(WindowInsetsCompat.Type.ime())
}

private fun View.hideKeyboard(): Boolean {
    clearFocus()
    windowController()?.hide(WindowInsetsCompat.Type.ime())
    return true
}

private fun View.windowController(): WindowInsetsControllerCompat? =
    (context as? Activity)?.window?.let { WindowCompat.getInsetsController(it, this) }
