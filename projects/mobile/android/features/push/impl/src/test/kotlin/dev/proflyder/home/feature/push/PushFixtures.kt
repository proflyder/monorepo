package dev.proflyder.home.feature.push

internal object PushFixtures {
    val markdownNotify: Map<String, String> = mapOf(
        "type" to "phone_notify",
        "title" to "## **Дайджест**",
        "body" to "**Дайджест 1 декабря 2026**\n\n- [Сборка](https://example.test/b) _готова_\n```\n…\n```",
    )
    const val PLAIN_TITLE: String = "Дайджест"
    const val PLAIN_BODY: String = "Дайджест 1 декабря 2026\nСборка готова\n…"
}
