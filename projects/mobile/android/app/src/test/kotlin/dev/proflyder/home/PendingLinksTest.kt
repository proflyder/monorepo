package dev.proflyder.home

import android.content.Intent
import android.os.Bundle
import androidx.fragment.app.Fragment
import dev.proflyder.home.core.access.AppAccessSource
import dev.proflyder.home.core.access.AppAccessState
import dev.proflyder.home.core.model.AppAccess
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.navigation.AppChromeState
import dev.proflyder.home.core.navigation.DeepLinkResolver
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.FeatureEntry
import dev.proflyder.home.core.navigation.FeatureRegistry
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.navigation.NotificationTargets
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PendingLinksTest {
    private class Entry(override val id: String, override val ownerOnly: Boolean) : FeatureEntry {
        override val order: Int = 0
        override val module: AppModule = AppModule.BASE
        override val titleRes: Int = android.R.string.ok
        override val iconRes: Int = android.R.drawable.ic_menu_help
        override val rootDestination: Destination = object : Destination {
            override val featureId: String = id
            override val route: String = id
        }

        override fun createFragment(destination: Destination): Fragment = Fragment()
    }

    private class RecordingNavigator : Navigator {
        val opened = mutableListOf<String>()
        override val chrome = MutableStateFlow(AppChromeState("home", 0))

        override fun selectTab(featureId: String) {
            opened += featureId
        }

        override fun navigate(destination: Destination) = Unit
        override fun openRoute(route: String): Boolean = opened.add(route)
        override fun back(): Boolean = false
    }

    private class Access : AppAccessSource {
        override val state = MutableStateFlow<AppAccessState>(AppAccessState.Unknown)

        fun ready(owner: Boolean) {
            state.value = AppAccessState.Ready(AppAccess("Phone", AppModule.entries.toSet(), owner))
        }
    }

    private val access = Access()
    private val navigator = RecordingNavigator()
    private val source = DeepLinkSource { intent -> intent.getStringExtra(LINK).also { intent.removeExtra(LINK) } }
    private val registry = FeatureRegistry(listOf(Entry("secrets", ownerOnly = true), Entry("music", ownerOnly = false)))
    private val links = links()

    private fun links() = PendingLinks(
        DeepLinkResolver(setOf(source), NotificationTargets(registry), access),
        access,
        navigator,
        CoroutineScope(Dispatchers.Unconfined),
    )

    private fun link(id: String): Intent = Intent().putExtra(LINK, "home://$id")

    @Test
    fun anOwnerLinkWaitsForTheAccessState() {
        links.open(link("secrets"))
        assertEquals(emptyList<String>(), navigator.opened)

        access.ready(owner = true)

        assertEquals(listOf("secrets"), navigator.opened)
    }

    @Test
    fun anOwnerLinkIsDroppedForAnotherUser() {
        links.open(link("secrets"))
        access.ready(owner = false)
        access.ready(owner = true)

        assertEquals(emptyList<String>(), navigator.opened)
    }

    @Test
    fun anOrdinaryLinkOpensAtOnceAndReplacesAWaitingOne() {
        links.open(link("secrets"))
        links.open(link("music"))
        access.ready(owner = true)

        assertEquals(listOf("music"), navigator.opened)
    }

    @Test
    fun aWaitingLinkSurvivesRecreation() {
        links.open(link("secrets"))
        val state = Bundle().also(links::save)
        val restoredNavigator = RecordingNavigator()
        val restored = PendingLinks(
            DeepLinkResolver(setOf(source), NotificationTargets(registry), access),
            access,
            restoredNavigator,
            CoroutineScope(Dispatchers.Unconfined),
        )
        restored.restore(state)
        access.ready(owner = true)

        assertEquals(listOf("secrets"), restoredNavigator.opened)
    }

    @Test
    fun anOpenedLinkIsNotSaved() {
        links.open(link("music"))
        val state = Bundle().also(links::save)
        links().restore(state)

        assertEquals(listOf("music"), navigator.opened)
    }

    @Test
    fun theSavedStateHasTheRouteAndNothingElseOfTheIntent() {
        links.open(link("secrets").putExtra("token", "one-time"))
        val state = Bundle().also(links::save)

        assertEquals(setOf("pending_link"), state.keySet())
        assertEquals("home://secrets", state.getString("pending_link"))
    }

    private companion object {
        const val LINK = "link"
    }
}
