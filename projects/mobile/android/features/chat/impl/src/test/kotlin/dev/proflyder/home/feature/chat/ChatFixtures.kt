package dev.proflyder.home.feature.chat

import dev.proflyder.home.core.model.ChatActionStyle
import dev.proflyder.home.core.model.ChatAlert
import dev.proflyder.home.core.model.ChatCard
import dev.proflyder.home.core.model.ChatCardAction
import dev.proflyder.home.core.model.ChatCardLink
import dev.proflyder.home.core.model.ChatCardReply
import dev.proflyder.home.core.model.ChatCardState
import dev.proflyder.home.core.model.ChatAttachment
import dev.proflyder.home.core.model.ChatAttachmentKind
import dev.proflyder.home.core.model.ChatKind
import dev.proflyder.home.core.model.ChatMessage
import dev.proflyder.home.core.model.ChatQuote
import dev.proflyder.home.core.model.ChatRole
import dev.proflyder.home.core.model.ChatStatus
import dev.proflyder.home.core.model.ChatPreview
import dev.proflyder.home.core.model.ChatSession

internal object ChatFixtures {
    val assistants = dev.proflyder.home.core.model.AssistantChoice(
        listOf(
            dev.proflyder.home.core.model.AssistantInstance("personal", "Личный"),
            dev.proflyder.home.core.model.AssistantInstance("work", "Рабочий"),
        ),
        selectedId = "personal",
    )

    const val NOON = 1_795_129_665_000L
    private const val MINUTE = 60_000L

    fun message(
        id: String,
        seq: Long,
        role: ChatRole,
        text: String,
        status: ChatStatus = ChatStatus.DONE,
        clientId: String? = null,
        replyTo: ChatQuote? = null,
        version: Long = seq,
        error: String? = null,
    ): ChatMessage = ChatMessage(
        id = id,
        seq = seq,
        version = version,
        clientId = clientId,
        role = role,
        kind = ChatKind.TEXT,
        text = text,
        replyTo = replyTo,
        status = status,
        errorKey = error,
        createdAtMillis = NOON + seq * MINUTE,
        updatedAtMillis = NOON + seq * MINUTE,
    )

    val voice: ChatMessage = message("m10", 10, ChatRole.USER, "", clientId = "c10").copy(
        kind = ChatKind.VOICE,
        attachments = listOf(ChatAttachment("f_v", ChatAttachmentKind.VOICE, "audio/wav", 64_044, "voice.wav", 7_400)),
        transcript = "Включи свет в гостиной и поставь музыку",
    )

    val log: ChatMessage = message("m12", 12, ChatRole.USER, "Что не так в этом логе?", clientId = "c12").copy(
        kind = ChatKind.FILE,
        attachments = listOf(ChatAttachment("f_l", ChatAttachmentKind.FILE, "text/plain", 18_432, "scheduler.log", null)),
    )

    val watchCard = ChatCard(
        title = "Релиз 7.2: сборка упала",
        meta = "Нужно решение до 18:00",
        body = "**Сборка** `android-release` упала на тесте `CheckoutFlow`.\n- повтор не помог\n- флейк исключён",
        links = listOf(ChatCardLink("RM-8148", "https://tracker.example.org/RM-8148"), ChatCardLink("PR 552", "https://git.example.org/pr/552")),
        actions = listOf(
            ChatCardAction("draft", "Черновик ответа"),
            ChatCardAction("explain", "Объяснить"),
            ChatCardAction("to-track", "В трек"),
        ),
    )

    val replyCard = ChatCard(
        title = "Вопрос от поддержки",
        meta = "Ждут ответа",
        body = "Спрашивают, когда выйдет исправление.",
        actions = listOf(
            ChatCardAction("reply-send", "Отправить", ChatActionStyle.PRIMARY, "Отправить этот ответ?"),
            ChatCardAction("reply-edit", "Изменить"),
            ChatCardAction("reply-skip", "Не отвечать"),
        ),
        reply = ChatCardReply("#support", "Исправление выйдет завтра утром."),
    )

    val trackCard = ChatCard(
        title = "Договор с подрядчиком",
        meta = "Ждут меня · обновлён сегодня",
        body = "**Дальше:** согласовать правки с юристом",
        links = listOf(ChatCardLink("Тред", "https://chat.example.org/t/42")),
        actions = listOf(
            ChatCardAction("track-refresh", "Обновить"),
            ChatCardAction("track-close", "Закрыть", ChatActionStyle.DANGER, "Закрыть трек?"),
            ChatCardAction("track-propose", "Предложить ответ"),
        ),
    )

    val workerChoicesCard = trackCard.copy(
        actions = listOf(
            ChatCardAction("track-refresh", "Обновить"),
            ChatCardAction("track-worker-start", "Запустить", ChatActionStyle.PRIMARY),
            ChatCardAction("track-worker-comment", "С комментарием"),
            ChatCardAction("track-worker-cancel", "Отмена"),
        ),
    )

    val workerAskingCard = trackCard.copy(
        body = "**Дальше:** Откатить или чинить вперёд?",
        actions = listOf(
            ChatCardAction("track-refresh", "Обновить"),
            ChatCardAction("track-worker-answer", "Ответить"),
            ChatCardAction("track-worker-stop", "Остановить", ChatActionStyle.DANGER, "Остановить воркера?"),
        ),
        stateNote = "Воркер ждёт ответа: thr_w1",
    )

    val longTrackCard = trackCard.copy(
        title = "Сборки для клиента",
        meta = "Ждут меня · обновлён 2026-11-30 13:45",
        body = "Статус: Ждут меня\nСледующий шаг: Ответить на два вопроса: как сделать лучше со стороны клиента " +
            "и как иначе выгружать сборки.\n\nОтвет в личные сообщения.\n\nПоследнее: изучаю оба вопроса, вернусь с ответом.",
    )

    val doneCard = trackCard.copy(
        title = "Сертификат VPN",
        meta = "Закрыт · обновлён вчера",
        body = "",
        state = ChatCardState.DONE,
        stateNote = "Трек T-12 закрыт.",
    )

    fun card(id: String, seq: Long, card: ChatCard, text: String = card.title): ChatMessage =
        message(id, seq, ChatRole.ASSISTANT, text).copy(card = card)

    fun alert(id: String, seq: Long, severity: String, resolved: Boolean): ChatMessage =
        message(id, seq, ChatRole.SYSTEM, "🔴 KubePodCrashLooping\n🔎 a1b2c3d4e5f6").copy(
            kind = ChatKind.ALERT,
            alert = ChatAlert(
                fingerprint = "a1b2c3d4e5f60718",
                name = if (severity == "critical") "KubePodCrashLooping" else "PinsStale",
                severity = severity,
                resolved = resolved,
                summary = if (severity == "critical") "scheduler перезапускается" else "Пины образов старше суток",
                description = when {
                    resolved -> ""
                    severity == "critical" -> "3 рестарта за 10 минут, последний — OOMKilled"
                    else -> "Последний успешный pins-job был 26 часов назад"
                },
                namespace = if (severity == "critical") "home-assistant" else "flux-system",
                target = if (severity == "critical") "scheduler-7d9" else "home-app-pins",
                startsAtMillis = NOON + seq * MINUTE,
                endsAtMillis = if (resolved) NOON + (seq + 30) * MINUTE else null,
                runbookUrl = "https://runbooks.example.com/crash",
            ),
        )

    val conversation: List<ChatMessage> = listOf(
        message("m1", 1, ChatRole.USER, "Включи свет в гостиной", clientId = "c1"),
        message("m2", 2, ChatRole.ASSISTANT, "Готово: **свет в гостиной** включён."),
        message(
            "m3",
            3,
            ChatRole.USER,
            "А что с сервисами?",
            clientId = "c2",
            replyTo = ChatQuote("m2", ChatRole.ASSISTANT, "Готово: **свет в гостиной** включён."),
        ),
        message(
            "m4",
            4,
            ChatRole.ASSISTANT,
            "Всё в норме, кроме одного:\n\n- `scheduler` — 2 рестарта за час\n- Pulsar отвечает\n\nПодробности: https://grafana.home.example.com/d/k8s",
        ),
        message("m5", 5, ChatRole.USER, "Перезапусти scheduler", clientId = "c3"),
        message("m6", 6, ChatRole.ASSISTANT, "Перезапуск", status = ChatStatus.FAILED, error = "chat_upstream_failed"),
    )

    fun session(
        id: String,
        title: String? = null,
        preview: ChatPreview? = null,
        pinned: Boolean = false,
        archived: Boolean = false,
        updatedAt: Long = NOON,
    ): ChatSession = ChatSession(id, title, pinned, archived, preview, NOON - DAY, updatedAt)

    private const val DAY = 86_400_000L

    val speaker: ChatSession = session(
        "speaker",
        "Колонка",
        ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, "Готово, свет в гостиной включён.", ChatStatus.DONE),
        pinned = true,
        updatedAt = NOON - 3 * DAY,
    ).copy(speaker = true)

    val alerts: ChatSession = session(
        "alerts",
        "Алерты",
        ChatPreview(ChatRole.SYSTEM, ChatKind.ALERT, "", ChatStatus.DONE),
        pinned = true,
        updatedAt = NOON - 4 * DAY,
    ).copy(alerts = true)

    val speakerConversation: List<ChatMessage> = listOf(
        message("v1", 1, ChatRole.USER, "Включи свет в гостиной", clientId = "voice-1"),
        message("v2", 2, ChatRole.ASSISTANT, "Готово, свет в гостиной включён."),
        message("v3", 3, ChatRole.USER, "Поставь что-нибудь спокойное", clientId = "voice-2"),
        message("v4", 4, ChatRole.ASSISTANT, "Включаю спокойный плейлист на колонке."),
        message("v5", 5, ChatRole.USER, "Какая погода завтра?", clientId = "app-3"),
        message("v6", 6, ChatRole.ASSISTANT, "Завтра +4 и облачно, к вечеру небольшой дождь."),
    )

    const val DRAFT = "Подними лимит памяти до 512 МБ\nи перезапусти, потом проверь логи ещё раз"

    val sessions: List<ChatSession> = listOf(
        session(
            "home-app",
            "Главный чат",
            ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, "Свет в гостиной включён, музыка играет на колонке.", ChatStatus.DONE),
            pinned = true,
            updatedAt = NOON + 40 * MINUTE,
        ),
        session(
            "s_trip",
            "Поездка в Алматы",
            ChatPreview(ChatRole.USER, ChatKind.TEXT, "Собери список вещей на три дня в горы", ChatStatus.DONE),
            updatedAt = NOON + 25 * MINUTE,
        ),
        session(
            "s_k3s",
            "Почему падает scheduler",
            ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, "", ChatStatus.STREAMING),
            updatedAt = NOON + 12 * MINUTE,
        ),
        session(
            "s_shop",
            "Покупки на выходные",
            ChatPreview(ChatRole.USER, ChatKind.VOICE, "", ChatStatus.DONE),
            updatedAt = NOON - DAY,
        ),
        session("s_new", null, null, updatedAt = NOON - 3 * DAY),
        session(
            "s_old",
            "Ремонт ванной",
            ChatPreview(ChatRole.ASSISTANT, ChatKind.TEXT, "Готово, смета в заметках.", ChatStatus.DONE),
            archived = true,
            updatedAt = NOON - 30 * DAY,
        ),
    )

    const val RUN_DRAFT = "/run "
    const val SLASH_DRAFT = "/"

    val commands: List<dev.proflyder.home.core.model.ChatCommand> = listOf(
        dev.proflyder.home.core.model.ChatCommand(
            "run",
            "Запустить наблюдение",
            "[наблюдение]",
            listOf(
                dev.proflyder.home.core.model.ChatCommandOption("inbox", "Входящие", NOON + 2 * 3_600_000),
                dev.proflyder.home.core.model.ChatCommandOption("digest", "Дайджест", NOON + DAY),
            ),
        ),
        dev.proflyder.home.core.model.ChatCommand("sync", "Синхронизировать треки"),
        dev.proflyder.home.core.model.ChatCommand("new", "Новый чат"),
        dev.proflyder.home.core.model.ChatCommand("chats", "Список чатов"),
    )

    val manyCommands: List<dev.proflyder.home.core.model.ChatCommand> = commands + listOf(
        dev.proflyder.home.core.model.ChatCommand("tracks", "Показать треки"),
        dev.proflyder.home.core.model.ChatCommand("digest", "Собрать дайджест"),
        dev.proflyder.home.core.model.ChatCommand("alerts", "Последние алерты"),
        dev.proflyder.home.core.model.ChatCommand("help", "Справка по командам"),
    )

    fun watchHeader(running: Boolean = false, error: String? = null) = dev.proflyder.home.core.model.ChatSessionHeader(
        sessionId = "watch-inbox",
        kind = dev.proflyder.home.core.model.ChatHeaderKind.WATCH,
        title = "Входящие",
        nextRunMillis = NOON + 2 * 3_600_000,
        running = running,
        lastError = error,
        actions = listOf(
            dev.proflyder.home.core.model.ChatHeaderAction(dev.proflyder.home.core.model.ChatHeaderActionKind.RUN, "Запустить сейчас", "inbox", "/run inbox"),
        ),
    )

    val tracksHeader = dev.proflyder.home.core.model.ChatSessionHeader(
        sessionId = "tracks",
        kind = dev.proflyder.home.core.model.ChatHeaderKind.TRACKS,
        title = "Треки",
        counts = listOf(
            dev.proflyder.home.core.model.ChatStatusCount("waiting_me", "Ждут меня", 4),
            dev.proflyder.home.core.model.ChatStatusCount("waiting_others", "Ждут других", 8),
            dev.proflyder.home.core.model.ChatStatusCount("in_progress", "В работе", 4),
        ),
        actions = listOf(
            dev.proflyder.home.core.model.ChatHeaderAction(dev.proflyder.home.core.model.ChatHeaderActionKind.SYNC, "Синхронизировать", null, "/sync"),
        ),
    )

    val suggestions = listOf(
        dev.proflyder.home.core.model.ChatSuggestion("Показать ещё", "Покажи ещё"),
        dev.proflyder.home.core.model.ChatSuggestion("Запустить снова", "/run inbox"),
    )
}
