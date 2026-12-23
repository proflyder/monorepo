package dev.proflyder.home.core.data

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    EntityStoreTest::class,
    ListLoadStateTest::class,
    EntitySyncTest::class,
    FeatureScopeTest::class,
    PagedListTest::class,
    PagingReducerTest::class,
)
class AllDataTests
