package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.ControlAction
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.ControlKind
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.scenarios.ScenarioRepository
import java.lang.reflect.Proxy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DeviceCommandsTest {
    private val repository = FakeControlRepository()
    private val scenarios = Proxy.newProxyInstance(
        ScenarioRepository::class.java.classLoader,
        arrayOf(ScenarioRepository::class.java),
    ) { _, method, _ -> error("unexpected ${method.name}") } as ScenarioRepository
    private val commands = DeviceCommands(repository, scenarios)
    private val station = ControlEntry(
        id = "action.station_speak",
        kind = ControlKind.ACTION,
        title = "Station",
        room = "",
        icon = "",
        actions = setOf(ControlAction.SPEAK),
        power = null,
        available = true,
    )

    @Test
    fun aSpokenTextIsTrimmedAndQueued() = runTest {
        val event = commands.perform(DeviceCommand.Speak(station, "  Good evening "))
        assertEquals(ControlEvent.Notice(ControlNotice.ScenarioQueued("Station")), event)
        assertEquals(listOf("action.station_speak speak Good evening"), repository.calls)
    }

    @Test
    fun aRefusedCommandReportsItsFailure() = runTest {
        repository.result = Outcome.Failure(RemoteFailure.Unauthorized)
        val event = commands.perform(DeviceCommand.Power(station, on = true))
        assertEquals(ControlEvent.Failure(RemoteFailure.Unauthorized), event)
    }

    @Test
    fun anUnavailableEntryIsNotCalled() = runTest {
        assertNull(commands.perform(DeviceCommand.Press(station.copy(available = false))))
        assertEquals(emptyList<String>(), repository.calls)
    }
}
