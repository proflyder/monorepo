package dev.proflyder.home.core.hub

import java.io.Closeable
import kotlinx.coroutines.suspendCancellableCoroutine

internal suspend fun <T> closingOnCancel(resource: Closeable, block: () -> T): T =
    suspendCancellableCoroutine { continuation ->
        continuation.invokeOnCancellation { runCatching(resource::close) }
        continuation.resumeWith(runCatching(block))
    }
