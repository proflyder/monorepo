package dev.proflyder.home.core.text

import org.junit.Assert.assertEquals
import org.junit.Test

class PlainTextTest {
    @Test
    fun everyLineIsStrippedAndDecorationIsDropped() {
        PlainTextFixtures.cases.forEach { case ->
            assertEquals(case.source, case.lines, PlainText.lines(case.source))
            assertEquals(case.source, case.lines.lineSequence().first(), PlainText.firstLine(case.source))
        }
    }
}
