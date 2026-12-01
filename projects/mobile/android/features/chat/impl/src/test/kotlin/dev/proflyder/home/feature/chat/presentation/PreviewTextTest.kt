package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.feature.chat.PreviewFixtures
import dev.proflyder.home.feature.chat.presentation.sessions.PreviewText
import org.junit.Assert.assertEquals
import org.junit.Test

class PreviewTextTest {
    @Test
    fun markdownBecomesPlainText() {
        PreviewFixtures.cases.forEach { case ->
            assertEquals(case.source, case.plain, PreviewText.plain(case.source))
        }
    }
}
