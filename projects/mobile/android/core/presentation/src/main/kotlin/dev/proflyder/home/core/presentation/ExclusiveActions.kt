package dev.proflyder.home.core.presentation

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

class ExclusiveActions(
    private val scope: CoroutineScope,
    private val onBusy: (Boolean) -> Unit = {},
    private val onFailure: (RemoteFailure) -> Unit,
) {
    private val running = mutableSetOf<String>()

    fun <T> run(key: String, action: suspend () -> Outcome<T>, onSuccess: (T) -> Unit) {
        runAll(key, listOf(Unit)) { _ -> action().settle(onSuccess) }
    }

    fun <T> runAll(key: String, targets: List<T>, step: suspend (T) -> RemoteFailure?) {
        if (targets.isEmpty() || !running.add(key)) return
        onBusy(true)
        scope.launch { finish(key, targets.firstNotNullOfOrNull { step(it) }) }
    }

    private fun finish(key: String, failure: RemoteFailure?) {
        running.remove(key)
        onBusy(running.isNotEmpty())
        failure?.let(onFailure)
    }
}

fun <T> Outcome<T>.settle(onSuccess: (T) -> Unit): RemoteFailure? = when (this) {
    is Outcome.Success -> {
        onSuccess(value)
        null
    }
    is Outcome.Failure -> failure
}
