package dev.proflyder.home.core.network

import kotlinx.coroutines.flow.Flow

interface RouteGate {
    suspend fun await()

    suspend fun awaitOutsideTunnel() = await()
}

interface RouteCondition {
    val ready: Flow<Boolean>

    val tunnel: Boolean get() = false
}
