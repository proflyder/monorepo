package dev.proflyder.home.feature.call.session

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal class CallSession(private val appScope: CoroutineScope, private val previous: Job?) {
    val job: Job = SupervisorJob(appScope.coroutineContext[Job])
    private val scope = appScope + job
    private val signalling = Mutex()
    private val media = CallMediaLink()

    fun launch(block: suspend CoroutineScope.() -> Unit): Job = scope.launch(block = block)

    suspend fun awaitPrevious() {
        previous?.join()
    }

    suspend fun <T> exclusive(block: suspend (CallMediaLink) -> T): T = signalling.withLock { block(media) }

    fun close() {
        job.cancel()
        appScope.launch { exclusive { it.close() } }
    }
}
