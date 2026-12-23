package dev.proflyder.home.core.settings

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StorageReason
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test

class StoredTokenSourceTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun aTokenIsSavedAfterAFailedRead() = runBlocking {
        val source = source(FlakyStore(testDataStore(scope)))

        assertEquals(Outcome.Success(Unit), withTimeout(TIMEOUT) { source.write("token") })
        assertEquals("token", source.state.value.token)
    }

    @Test
    fun aTokenThatCannotBeReadBackIsAStorageFailure() = runBlocking {
        val source = source(testDataStore(scope), WriteOnlyCipher)

        val result = withTimeout(TIMEOUT) { source.write("token") }

        assertEquals(Outcome.Failure(RemoteFailure.Storage(StorageReason.TOKEN_ENCRYPTION)), result)
        assertEquals(TokenStatus.UNREADABLE, source.state.value.status)
    }

    @Test
    fun anUnreadableTokenCanBeReplacedAndRemoved() = runBlocking {
        val disk = testDataStore(scope)
        withTimeout(TIMEOUT) { source(disk, PrefixCipher("old:")).write("token") }
        val source = source(disk)

        assertEquals(Outcome.Success(Unit), withTimeout(TIMEOUT) { source.write("token") })
        assertEquals(Outcome.Success(Unit), withTimeout(TIMEOUT) { source.write(null) })
        assertEquals(TokenStatus.ABSENT, source.state.value.status)
    }

    private fun source(disk: DataStore<Preferences>, cipher: TokenCipher = PrefixCipher("new:")) =
        StoredTokenSource(disk, cipher, Dispatchers.IO, scope)

    private object WriteOnlyCipher : TokenCipher {
        override fun encrypt(plaintext: String): String = "sealed"

        override fun decrypt(encoded: String): String? = null
    }

    private class FlakyStore(private val disk: DataStore<Preferences>) : DataStore<Preferences> by disk {
        private val reads = AtomicInteger()

        override val data: Flow<Preferences> = flow {
            if (reads.getAndIncrement() == 0) throw IOException("read failed")
            emitAll(disk.data)
        }
    }

    private companion object {
        const val TIMEOUT = 10_000L
    }
}
