package dev.proflyder.home.feature.chat.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.job
import kotlinx.coroutines.plus

internal class OpenConversation(parent: CoroutineScope, create: (CoroutineScope) -> LiveChatRepository) {
    private val lifetime: Job = SupervisorJob(parent.coroutineContext.job)

    val repository: LiveChatRepository = create(parent + lifetime)

    fun close() = lifetime.cancel()

    suspend fun delete() {
        lifetime.cancelAndJoin()
        repository.clear()
    }
}
