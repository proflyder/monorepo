package dev.proflyder.home.core.settings

import android.content.Context
import androidx.core.net.toUri
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext

enum class BackupOutcome {
    EXPORTED,
    IMPORTED,
    UNREADABLE,
    FAILED,
}

interface AppDataBackup {
    suspend fun exportTo(uri: String): BackupOutcome

    suspend fun importFrom(uri: String): BackupOutcome
}

@ContributesBinding(AppScope::class)
@Inject
class PreferencesAppDataBackup(
    private val context: Context,
    private val dataStore: DataStore<Preferences>,
    private val groups: Set<SealedPreferences>,
    @IoDispatcher private val io: CoroutineDispatcher,
) : AppDataBackup {
    private val sealed: Set<String> by lazy { groups.flatMap { group -> group.entries.flatMap(::namesOf) }.toSet() }

    override suspend fun exportTo(uri: String): BackupOutcome = withContext(io) {
        suspendRunCatching {
            val text = PortablePreferences.encode(dataStore.data.first(), sealed)
            val stream = context.contentResolver.openOutputStream(uri.toUri(), MODE_TRUNCATE) ?: error("no output stream")
            stream.use { it.write(text.toByteArray()) }
        }.fold({ BackupOutcome.EXPORTED }, { BackupOutcome.FAILED })
    }

    override suspend fun importFrom(uri: String): BackupOutcome = withContext(io) {
        val text = suspendRunCatching { read(uri) }.getOrNull() ?: return@withContext BackupOutcome.UNREADABLE
        val values = PortablePreferences.decode(text, sealed) ?: return@withContext BackupOutcome.UNREADABLE
        suspendRunCatching { dataStore.edit { PortablePreferences.apply(it, values) } }
            .fold({ BackupOutcome.IMPORTED }, { BackupOutcome.FAILED })
    }

    private fun read(uri: String): String? =
        context.contentResolver.openInputStream(uri.toUri())?.use { stream ->
            stream.readBytes().takeIf { it.size <= MAX_BYTES }?.decodeToString()
        }

    private fun namesOf(entry: SealedEntry): List<String> = listOf(entry.key.name) + entry.companions.map { it.name }

    private companion object {
        const val MODE_TRUNCATE = "wt"
        const val MAX_BYTES = 1024 * 1024
    }
}
