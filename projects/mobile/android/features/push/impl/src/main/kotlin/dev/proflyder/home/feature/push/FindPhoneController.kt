package dev.proflyder.home.feature.push

import android.content.Context
import androidx.core.content.ContextCompat
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@Inject
internal class FindPhoneController(
    private val context: Context,
    private val notifier: PushNotifier,
    private val scope: CoroutineScope,
) {
    private val state = MutableStateFlow(FindPhoneState())

    val ringing: StateFlow<FindPhoneState> = state.asStateFlow()

    private var timeout: Job? = null

    fun start(reason: String) {
        val alreadyActive = state.value.active
        ring(reason)
        if (alreadyActive) return
        timeout?.cancel()
        timeout = scope.launch {
            delay(FindPhoneTiming.AUTO_STOP_MILLIS)
            stop()
        }
    }

    fun screenShown() {
        val current = state.value
        if (current.active && !current.sounding) ring(current.reason)
    }

    fun stop() {
        timeout?.cancel()
        timeout = null
        state.value = FindPhoneState()
        runCatching { context.startService(FindPhoneService.stopIntent(context)) }
        notifier.cancelRing()
    }

    private fun ring(reason: String) {
        state.value = FindPhoneState(active = true, reason = reason, sounding = true)
        runCatching { ContextCompat.startForegroundService(context, FindPhoneService.startIntent(context, reason)) }
            .onFailure { notifyInstead(reason) }
    }

    private fun notifyInstead(reason: String) {
        state.value = FindPhoneState(active = true, reason = reason, sounding = false)
        notifier.showRing(reason)
    }
}

internal data class FindPhoneState(
    val active: Boolean = false,
    val reason: String = "",
    val sounding: Boolean = false,
)

internal object FindPhoneTiming {
    const val AUTO_STOP_MILLIS: Long = 60_000

    const val MAX_REQUEST_AGE_MILLIS: Long = 5 * 60_000

    fun isExpired(sentAtMillis: Long, nowMillis: Long): Boolean =
        sentAtMillis > 0 && nowMillis - sentAtMillis > MAX_REQUEST_AGE_MILLIS
}
