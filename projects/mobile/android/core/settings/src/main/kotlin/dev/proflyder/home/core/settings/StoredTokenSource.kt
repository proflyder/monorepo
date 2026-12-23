package dev.proflyder.home.core.settings

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.StorageReason
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.core.runtime.Backoff
import java.io.IOException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.FlowCollector
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.retryWhen
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal data class StoredToken(val status: TokenStatus, val token: String? = null, val ciphertext: String? = null) {
    companion object {
        val Loading = StoredToken(TokenStatus.LOADING)
    }
}

internal class StoredTokenSource(
    private val dataStore: DataStore<Preferences>,
    private val cipher: TokenCipher,
    private val io: CoroutineDispatcher,
    scope: CoroutineScope,
) {
    private val writes = Mutex()

    val state: StateFlow<StoredToken> = dataStore.data
        .retryWhen { cause, attempt -> (cause is IOException).also { if (it) waitForReadableFile(attempt) } }
        .map(::decode)
        .flowOn(io)
        .stateIn(scope, SharingStarted.Eagerly, StoredToken.Loading)

    private suspend fun FlowCollector<Preferences>.waitForReadableFile(attempt: Long) {
        emit(emptyPreferences())
        delay(READ_BACKOFF.delayFor(attempt))
    }

    suspend fun write(token: String?): Outcome<Unit> = writes.withLock { writeLocked(token) }

    private suspend fun writeLocked(token: String?): Outcome<Unit> {
        val encrypted = withContext(io) { runCatching { token?.let(cipher::encrypt) } }
            .getOrElse { return Outcome.Failure(RemoteFailure.Storage(StorageReason.TOKEN_ENCRYPTION)) }
        suspendRunCatching { dataStore.edit { it.store(encrypted) } }.onFailure { failure ->
            if (failure !is IOException) throw failure
            return Outcome.Failure(RemoteFailure.Storage(StorageReason.SETTINGS_WRITE))
        }
        val stored = state.first { it.status != TokenStatus.LOADING && it.ciphertext == encrypted }
        if (stored.token != token) return Outcome.Failure(RemoteFailure.Storage(StorageReason.TOKEN_ENCRYPTION))
        return Outcome.Success(Unit)
    }

    private fun decode(preferences: Preferences): StoredToken {
        val ciphertext = preferences[KEY_TOKEN_CIPHERTEXT] ?: return StoredToken(TokenStatus.ABSENT)
        val token = cipher.decrypt(ciphertext)?.takeIf(ConnectionConfig::isTokenValid)
        return StoredToken(if (token != null) TokenStatus.AVAILABLE else TokenStatus.UNREADABLE, token, ciphertext)
    }

    private fun androidx.datastore.preferences.core.MutablePreferences.store(ciphertext: String?) {
        if (ciphertext != null) this[KEY_TOKEN_CIPHERTEXT] = ciphertext else remove(KEY_TOKEN_CIPHERTEXT)
    }

    companion object {
        private val READ_BACKOFF = Backoff()
        val KEY_TOKEN_CIPHERTEXT = stringPreferencesKey("bearer_token_ciphertext")
    }
}
