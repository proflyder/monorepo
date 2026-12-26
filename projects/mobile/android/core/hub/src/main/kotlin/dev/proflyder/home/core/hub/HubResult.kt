package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.DenyCode
import agenthub.protocol.ContractViolation
import java.io.EOFException
import java.io.IOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import javax.net.ssl.SSLException

enum class HubFailure {
    UNREACHABLE,
    TIMED_OUT,
    NODE_KEY_MISMATCH,
    HANDSHAKE,
    NODE_OFFLINE,
    CLOSED,
    PROTOCOL,
    INTERNAL,
}

sealed interface HubResult<out T> {
    data class Success<T>(val value: T) : HubResult<T>

    data class Denied(val code: DenyCode, val retryAfterSeconds: Int) : HubResult<Nothing>

    data class Failed(val reason: HubFailure) : HubResult<Nothing>
}

inline fun <T, R> HubResult<T>.then(next: (T) -> HubResult<R>): HubResult<R> = when (this) {
    is HubResult.Success -> next(value)
    is HubResult.Denied -> this
    is HubResult.Failed -> this
}

fun <T, R> HubResult<T>.map(change: (T) -> R): HubResult<R> = then { HubResult.Success(change(it)) }

internal fun failureOf(error: Throwable): HubFailure {
    val chain = generateSequence(error) { it.cause }.take(MAX_CAUSES).toList()
    return when {
        chain.any { it is NodeKeyMismatchException } -> HubFailure.NODE_KEY_MISMATCH
        chain.any { it is ContractViolation } -> HubFailure.PROTOCOL
        chain.any(::isUnknownName) -> HubFailure.NODE_OFFLINE
        else -> connectionFailure(error)
    }
}

private fun isUnknownName(error: Throwable): Boolean =
    error is SSLException && UNKNOWN_NAME.containsMatchIn(error.message.orEmpty())

private fun connectionFailure(error: Throwable): HubFailure = when (error) {
    is SocketTimeoutException -> HubFailure.TIMED_OUT
    is UnknownHostException, is ConnectException, is NoRouteToHostException -> HubFailure.UNREACHABLE
    is SSLException -> HubFailure.HANDSHAKE
    is EOFException, is IOException -> HubFailure.CLOSED
    else -> HubFailure.INTERNAL
}

private const val MAX_CAUSES = 8

private val UNKNOWN_NAME = Regex("unrecognized[ _]name", RegexOption.IGNORE_CASE)
