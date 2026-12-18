package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.MotionPacket
import kotlinx.coroutines.flow.Flow

interface MotionClient {
    fun packets(): Flow<MotionPacket>
}
