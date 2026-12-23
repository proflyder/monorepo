package dev.proflyder.home.feature.secrets

import android.os.Looper
import android.view.View
import android.view.Window
import android.view.WindowManager
import dev.proflyder.home.core.navigation.RouteArgs
import dev.proflyder.home.feature.secrets.data.SecretsUnlockSession
import dev.proflyder.home.feature.secrets.presentation.SecretPathFragment
import dev.proflyder.home.feature.secrets.presentation.SecretPathIntent
import dev.proflyder.home.feature.secrets.presentation.SecretPathViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SecretsScreenSecureTest {
    private val unlock = SecretsUnlockSession()
    private val viewModel by lazy { SecretPathViewModel(FakeSecretsRepository(), unlock) }

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        val application = RuntimeEnvironment.getApplication() as SecretsTestApplication
        application.viewModel = viewModel
    }

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun secretScreensMarkTheWindowSecureAndClearItOnLeave() {
        val (activity, fragment) = show()

        assertTrue(activity.window.secure)

        activity.supportFragmentManager.beginTransaction().remove(fragment).commitNow()
        shadowOf(Looper.getMainLooper()).idle()

        assertFalse(activity.window.secure)
    }

    @Test
    fun aRefusedUnlockLeavesTheScreen() {
        val (activity, fragment) = show()

        assertEquals(1, activity.navigator.backs)
        assertEquals(View.INVISIBLE, fragment.requireView().visibility)
    }

    @Test
    fun aSecretScreenStaysHiddenUntilTheSecretsAreUnlocked() {
        val (_, fragment) = show()
        assertEquals(View.INVISIBLE, fragment.requireView().visibility)

        unlock.unlock()
        shadowOf(Looper.getMainLooper()).idle()

        assertEquals(View.VISIBLE, fragment.requireView().visibility)
    }

    @Test
    fun theDialogForANewValueIsHiddenFromCapture() {
        unlock.unlock()
        show()

        viewModel.dispatch(SecretPathIntent.EditRequest("token"))
        shadowOf(Looper.getMainLooper()).idle()

        assertTrue(checkNotNull(ShadowDialog.getLatestDialog().window).secure)
    }

    private fun show(): Pair<SecretsTestActivity, SecretPathFragment> {
        val activity = Robolectric.buildActivity(SecretsTestActivity::class.java).setup().get()
        val fragment = SecretPathFragment().apply {
            arguments = RouteArgs.bundle(SecretsPathDestination(FakeSecretsRepository.PATH))
        }
        activity.supportFragmentManager.beginTransaction().add(android.R.id.content, fragment).commitNow()
        shadowOf(Looper.getMainLooper()).idle()
        return activity to fragment
    }

    private val Window.secure: Boolean
        get() = attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
}
