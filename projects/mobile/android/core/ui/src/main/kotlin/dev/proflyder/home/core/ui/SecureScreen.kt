package dev.proflyder.home.core.ui

import android.app.Dialog
import android.view.Window
import android.view.WindowManager
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import java.util.WeakHashMap

class SecureScreen(private val window: Window) : DefaultLifecycleObserver {
    override fun onCreate(owner: LifecycleOwner) {
        holders[window] = held() + 1
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    override fun onDestroy(owner: LifecycleOwner) {
        holders[window] = held() - 1
        if (held() == 0) window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    private fun held(): Int = holders[window] ?: 0

    private companion object {
        val holders = WeakHashMap<Window, Int>()
    }
}

fun Dialog.hideFromCapture() {
    window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
}
