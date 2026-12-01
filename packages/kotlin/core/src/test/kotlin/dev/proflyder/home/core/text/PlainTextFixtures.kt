package dev.proflyder.home.core.text

internal object PlainTextFixtures {
    data class Case(val source: String, val lines: String)

    val cases: List<Case> = listOf(
        Case("**Дайджест 1 декабря 2026**\n\n- пункт _один_\n---\n…", "Дайджест 1 декабря 2026\nпункт один\n…"),
        Case("```\nval x = 1\n```", "val x = 1"),
        Case("**  **", ""),
    )
}
