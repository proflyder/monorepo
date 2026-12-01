package dev.proflyder.home.feature.chat

import dev.proflyder.home.core.model.ChatKind
import dev.proflyder.home.core.model.ChatPreview
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatSession
import dev.proflyder.home.core.model.ChatStatus

internal object PreviewFixtures {
    data class Case(val source: String, val plain: String)

    val cases: List<Case> = listOf(
        Case("**Рабочий дайджест 2026-12-01**\n\nТри задачи", "Рабочий дайджест 2026-12-01"),
        Case("## _Итоги_ ~~дня~~", "Итоги дня"),
        Case("snake_case_name stays", "snake_case_name stays"),
        Case("См. [PR #12](https://example.test/pr/12) и ![схема](x.png)", "См. PR #12 и схема"),
        Case("\n\n- [ ] купить   хлеб", "купить хлеб"),
        Case("1. первый шаг", "первый шаг"),
        Case("> > цитата", "цитата"),
        Case("```kotlin\nval x = 1\n```", "val x = 1"),
        Case("Запусти `mise run test` 🚀!", "Запусти mise run test 🚀!"),
        Case("---\nПосле линии", "После линии"),
        Case("**  **", ""),
    )

    val markdownSessions: List<ChatSession> = listOf(
        ChatFixtures.session(
            "s_digest",
            "Дайджест",
            ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, cases[0].source, ChatStatus.DONE),
        ),
        ChatFixtures.session(
            "s_links",
            "Ссылки",
            ChatPreview(ChatRole.USER, ChatKind.TEXT, cases[3].source, ChatStatus.DONE),
        ),
        ChatFixtures.session(
            "s_list",
            "Список",
            ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, cases[4].source, ChatStatus.DONE),
        ),
    )
}
