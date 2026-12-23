package dev.proflyder.home.core.ui

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.PersistableBundle
import android.os.SystemClock
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ProcessLifecycleOwner
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch

class SensitiveClipboard(
    private val context: Context,
    private val label: String,
    private val scope: CoroutineScope,
    private val returns: Flow<Unit> = emptyFlow(),
) {
    private val manager: ClipboardManager? = context.getSystemService(ClipboardManager::class.java)
    private val mutableCleared = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    private var pending: Job? = null

    val cleared: SharedFlow<Unit> = mutableCleared.asSharedFlow()

    fun copy(value: String) {
        val clipboard = manager ?: return
        val clip = ClipData.newPlainText(label, value)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            clip.description.extras = PersistableBundle().apply {
                putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
            }
        }
        clipboard.setPrimaryClip(clip)
        pending?.cancel()
        pending = scope.launch {
            awaitExpiry()
            if (clipboard.mayHold(value)) clear(clipboard)
        }
    }

    private suspend fun awaitExpiry() {
        val deadline = SystemClock.elapsedRealtime() + CLEAR_AFTER_MILLIS
        val timer = flow { emit(delay(CLEAR_AFTER_MILLIS)) }
        merge(timer, returns.filter { SystemClock.elapsedRealtime() >= deadline }).first()
    }

    private fun ClipboardManager.mayHold(value: String): Boolean {
        val clip = primaryClip ?: return true
        return clip.getItemAt(0)?.text?.toString() == value
    }

    private fun clear(clipboard: ClipboardManager) {
        erase(clipboard)
        mutableCleared.tryEmit(Unit)
    }

    private fun erase(clipboard: ClipboardManager) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            clipboard.clearPrimaryClip()
            return
        }
        clipboard.setPrimaryClip(ClipData.newPlainText("", ""))
    }

    companion object {
        private const val CLEAR_AFTER_MILLIS = 30_000L

        fun forProcess(context: Context, label: String): SensitiveClipboard =
            SensitiveClipboard(context.applicationContext, label, ProcessLifecycleOwner.get().lifecycleScope, processReturns())

        private fun processReturns(): Flow<Unit> = ProcessLifecycleOwner.get().lifecycle.currentStateFlow
            .filter { it.isAtLeast(Lifecycle.State.STARTED) }
            .map { }
    }
}
