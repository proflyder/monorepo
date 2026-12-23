package dev.proflyder.home.feature.access.data

import dev.proflyder.home.core.access.AccessRefresher
import dev.proflyder.home.core.data.EntityStore
import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.data.RefreshMode
import dev.proflyder.home.core.data.SyncSignals
import dev.proflyder.home.core.data.refreshWhenStale
import dev.proflyder.home.core.model.AccessToken
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.model.CreatedAccessToken
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.network.AccessApi
import dev.proflyder.home.feature.access.AccessRepository
import dev.proflyder.home.feature.access.AccessScope
import dev.proflyder.home.feature.access.AccessTokensState
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn

@SingleIn(AccessScope::class)
@Inject
internal class StoreAccessRepository(
    private val api: AccessApi,
    private val access: AccessRefresher,
    lifetime: FeatureLifetime,
    signals: SyncSignals,
) : AccessRepository {
    private val store = EntityStore(lifetime.scope, AccessToken::id, fetch = api::tokens)

    override val state: StateFlow<AccessTokensState> = combine(store.items, store.load) { tokens, load ->
        AccessTokensState(loading = load.refreshing, tokens = tokens, failure = load.failure)
    }.stateIn(lifetime.scope, SharingStarted.Eagerly, AccessTokensState())

    init {
        store.refresh(RefreshMode.SOFT)
        store.refreshWhenStale(signals, lifetime.scope)
    }

    override fun refresh() {
        access.refresh()
        store.refresh(RefreshMode.HARD)
    }

    override suspend fun create(name: String, modules: Set<AppModule>): Outcome<CreatedAccessToken> =
        store.commit({ api.createToken(name, modules) }) { upsert(it.access) }.also { access.refresh() }

    override suspend fun update(id: String, name: String, modules: Set<AppModule>): Outcome<AccessToken> {
        val current = store[id]
        val changed = modules.takeIf { it != current?.modules }
        val unknown = current?.unknownModules.orEmpty()
        return store.commit({ api.updateToken(id, name, changed, unknown) }) { upsert(it) }.also { access.refresh() }
    }

    override suspend fun revoke(id: String): Outcome<Unit> =
        store.commit({ api.revokeToken(id) }) { remove(id) }.also { access.refresh() }
}
