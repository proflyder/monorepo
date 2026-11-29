package dev.proflyder.home.feature.chat.presentation

import android.os.Bundle
import android.os.Looper
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.activity.addCallback
import androidx.fragment.app.Fragment
import androidx.fragment.app.FragmentActivity
import dev.proflyder.home.feature.chat.presentation.search.ChatSearch
import dev.proflyder.home.feature.chat.presentation.search.ownToolbarSearch
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ChatSearchBackTest {
    private val search = ChatSearch()

    internal class SearchScreen(private val search: ChatSearch) : Fragment() {
        override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View =
            FrameLayout(inflater.context)

        override fun onViewCreated(view: View, savedInstanceState: Bundle?) = ownToolbarSearch(search)
    }

    @Test
    fun firstBackClosesTheSearchAndClearsTheFilterSecondLeaves() {
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        var left = 0
        activity.onBackPressedDispatcher.addCallback { left++ }
        activity.supportFragmentManager.beginTransaction().add(android.R.id.content, SearchScreen(search)).commitNow()
        idle()
        assertTrue(search.state.value.available)
        search.open()
        search.type("гор")
        idle()
        activity.onBackPressedDispatcher.onBackPressed()
        idle()
        assertEquals(false, search.state.value.open)
        assertEquals("", search.state.value.query)
        assertEquals(0, left)
        activity.onBackPressedDispatcher.onBackPressed()
        idle()
        assertEquals(1, left)
    }

    @Test
    fun leavingTheScreenClosesTheSearch() {
        val controller = Robolectric.buildActivity(FragmentActivity::class.java).setup()
        controller.get().supportFragmentManager.beginTransaction().add(android.R.id.content, SearchScreen(search)).commitNow()
        search.open()
        search.type("гор")
        controller.pause().stop()
        idle()
        assertEquals(false, search.state.value.available)
        assertEquals("", search.state.value.query)
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()
}
