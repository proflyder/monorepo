package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.feature.chat.PreviewFixtures
import dev.proflyder.home.core.text.PlainText
import org.junit.Assert.assertEquals
import org.junit.Test

class PreviewTextTest {
    @Test
    fun markdownBecomesPlainText() {
        PreviewFixtures.cases.forEach { case ->
            assertEquals(case.source, case.plain, PlainText.firstLine(case.source))
        }
    }
}
