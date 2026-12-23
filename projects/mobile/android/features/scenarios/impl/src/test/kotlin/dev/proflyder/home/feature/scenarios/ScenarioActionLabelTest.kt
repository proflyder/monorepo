package dev.proflyder.home.feature.scenarios

import dev.proflyder.home.core.model.ControlAction
import dev.proflyder.home.feature.scenarios.presentation.ScenarioFormat
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "ru")
class ScenarioActionLabelTest {
    @Test
    fun everyKnownActionIsTranslated() {
        val context = RuntimeEnvironment.getApplication()
        val raw = ControlAction.entries.map { it.wire }.filter { ScenarioFormat.actionLabel(context, it) == it }
        assertEquals(emptyList<String>(), raw)
    }
}
