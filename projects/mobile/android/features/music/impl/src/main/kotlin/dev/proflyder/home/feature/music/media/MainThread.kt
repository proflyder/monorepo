package dev.proflyder.home.feature.music.media

import android.os.Handler
import android.os.Looper

internal class MainThread(val handler: Handler = Handler(Looper.getMainLooper())) {
    val isCurrent: Boolean get() = handler.looper.isCurrentThread

    fun run(block: () -> Unit) {
        if (isCurrent) block() else handler.post(block)
    }

    fun requireCurrent() = check(isCurrent) { OFF_MAIN }

    private companion object {
        const val OFF_MAIN = "Media session must be used on the main thread"
    }
}
