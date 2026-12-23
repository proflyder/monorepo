package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.DeviceIdentity
import dev.proflyder.home.core.operation.suspendRunCatching
import okhttp3.Interceptor
import okhttp3.Response

internal class DeviceOriginInterceptor(private val identity: DeviceIdentity) : Interceptor {
    @Volatile
    private var deviceId: String? = null

    suspend fun resolve() {
        if (deviceId != null) return
        deviceId = suspendRunCatching { identity.deviceId() }.getOrNull()?.takeIf { it.isNotBlank() }
    }

    override fun intercept(chain: Interceptor.Chain): Response {
        val id = deviceId ?: return chain.proceed(chain.request())
        return chain.proceed(chain.request().newBuilder().header(HEADER, id).build())
    }

    companion object {
        const val HEADER = "Home-Device-Id"
    }
}

internal class IdentifiedRouteGate(private val gate: RouteGate, private val origin: DeviceOriginInterceptor) : RouteGate {
    override suspend fun await() {
        gate.await()
        origin.resolve()
    }

    override suspend fun awaitOutsideTunnel() {
        gate.awaitOutsideTunnel()
        origin.resolve()
    }
}
