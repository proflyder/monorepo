pub const COMMAND_TEXT: &str = "Треки: сводка и карточки открытых";
pub const NONE_TEXT: &str = "Треки не настроены.";
pub const SYNC_LABEL: &str = "Синхронизировать";
pub const SYNC_STARTED_TEXT: &str = "Синхронизирую треки.";
pub const SYNC_BUSY_TEXT: &str = "Синхронизация уже идёт.";
pub const EMPTY_TEXT: &str = "Открытых треков нет.";
pub const SUMMARY_HEADER: &str = "**Треки** · {count} открытых";
pub const GROUP_HEADER: &str = "**{status} · {count}**";
pub const WAITING_ME: &str = "Ждут меня";
pub const WAITING_OTHERS: &str = "Ждут других";
pub const IN_PROGRESS: &str = "В работе";
pub const DONE: &str = "Закрыт";
pub const META_LINE: &str = "{status} · обновлён {updated}";
pub const NEXT_LINE: &str = "**Дальше:** {next}";
pub const TODAY: &str = "сегодня";
pub const YESTERDAY: &str = "вчера";
pub const DAYS_AGO: &str = "{count} дн. назад";
pub const WEEKS_AGO: &str = "{count} нед. назад";
pub const MORE_TEXT: &str = "Ещё {count} без карточек: /sync показывает первые {shown}.";

pub const REFRESH_LABEL: &str = "Обновить";
pub const CLOSE_LABEL: &str = "Закрыть";
pub const CLOSE_CONFIRM_TEXT: &str = "Закрыть трек? Карточка станет неактивной.";
pub const PROPOSE_LABEL: &str = "Предложить ответ";
pub const WORKER_LABEL: &str = "Воркер";
pub const WORKER_START_LABEL: &str = "Запустить";
pub const WORKER_COMMENT_LABEL: &str = "С комментарием";
pub const WORKER_CANCEL_LABEL: &str = "Отмена";
pub const WORKER_ANSWER_LABEL: &str = "Ответить";
pub const WORKER_STOP_LABEL: &str = "Остановить";
pub const WORKER_STOP_CONFIRM_TEXT: &str = "Остановить воркера и всё, что он запустил?";
pub const WORKER_COMMENT_PROMPT_TEXT: &str =
    "Напишите комментарий для воркера ответом на это сообщение.";
pub const WORKER_ANSWER_PROMPT_TEXT: &str = "Напишите ответ воркеру ответом на это сообщение.";
pub const WORKER_STARTED_TEXT: &str = "Воркер запущен: {thread}";
pub const WORKER_FAILED_TEXT: &str = "Воркер не запущен: {reason}";
pub const WORKER_INTERRUPTED_TEXT: &str =
    "Запуск воркера прервал перезапуск. Проверьте в T3 Code, не создан ли тред, и запустите снова.";
pub const WORKER_UNSURE_TEXT: &str =
    "Узел не ответил на запуск воркера. Проверяю, запустился ли он.";
pub const WORKER_NOT_SENT_TEXT: &str =
    "Запуск воркера прервал перезапуск, задача не отправлена. Запустите снова.";
pub const WORKER_THREAD: &str = "{id} (T3 Code)";
pub const WORKER_BUSY_TEXT: &str = "У трека уже работает воркер.";
pub const WORKER_UNAVAILABLE_TEXT: &str = "Агенты не настроены для этого экземпляра.";
pub const WORKER_FOREIGN_REASON: &str =
    "агенты работают через другую среду, запустите нового воркера.";
pub const WORKER_RUNNING_LINE: &str = "Воркер работает: {thread}";
pub const WORKER_ASKING_LINE: &str = "Воркер ждёт ответа: {thread}";
pub const WORKER_BLOCKED_LINE: &str = "Воркер ждёт решения в T3 Code: {thread}";
pub const WORKER_ANSWERED_TEXT: &str = "Ответ отправлен воркеру.";
pub const WORKER_ANSWER_FAILED_TEXT: &str = "Ответ не отправлен: {reason}";
pub const WORKER_NOT_ASKING_TEXT: &str = "Воркер сейчас ничего не спрашивает.";
pub const WORKER_STOPPED_TEXT: &str = "Воркер остановлен.";
pub const WORKER_STOP_FAILED_TEXT: &str = "Воркер не остановлен: {reason}";
pub const WORKER_ASK_NOTE: &str = "Воркер спрашивает: {text}";
pub const WORKER_ANSWER_NOTE: &str = "Ответ воркеру: {text}";
pub const WORKER_REVIEW_NOTE: &str = "Воркер закончил, нужна проверка: {text}";
pub const WORKER_DONE_NOTE: &str = "Воркер закончил: {text}";
pub const WORKER_FAILED_NOTE: &str = "Воркер упал: {text}";
pub const WORKER_GONE_NOTE: &str = "Тред воркера {thread} удалён или больше не виден.";
pub const WORKER_BLOCKED_NEXT: &str = "Открыть тред воркера в T3 Code и ответить ему";
pub const WORKER_ENDED_NEXT: &str = "Воркер остановлен на узле, проверьте его тред в T3 Code";
pub const WORKER_CUT_NEXT: &str = "Воркер закончил, отчёт обрезан: прочитайте его тред в T3 Code";
pub const WORKER_LOST_NEXT: &str = "За воркером больше не слежу: {reason}";
pub const WORKER_DONE_NEXT: &str = "Проверить итог воркера и закрыть трек: {text}";
pub const WORKER_SILENT_NEXT: &str = "Воркер закончил без отчёта, проверьте его тред";
pub const WORKER_SILENT_NOTE: &str = "Воркер закончил без отчёта";
pub const CLOSED_WITH_WORKER_TEXT: &str = "Трек {id} закрыт, воркер ещё работает.";
pub const WORKER_FAILED_NEXT: &str = "Воркер: ошибка: {text}";
pub const WORKER_RUNNING_NEXT: &str = "Воркер продолжает после ответа";
pub const CLOSED_TEXT: &str = "Трек {id} закрыт.";
pub const PROMOTED_TEXT: &str = "Трек {id} создан.";
pub const ABSORBED_NOTE: &str = "{source}: {title}";
pub const PROMOTED_NOTE: &str = "Из наблюдения {source}";

pub const TRACK_HEADER: &str = "Track:";
pub const OWNER_HEADER: &str = "Owner:";
pub const REFRESH_PROMPT: &str = "Refresh this track: check its sources and links for news, then save what changed with track_upsert or track_note (status, next_step). Answer in two short lines.";
pub const PROPOSE_PROMPT: &str = "Draft the reply the owner should send for this track and save it with track_upsert reply {target, draft}. Do not send anything: the owner gets a card with a Send button.";
pub const REPLY_CONTEXT: &str = "The owner replied to this track's card. Continue the track; save changes with the track tools.";

pub const WORKER_PROMPT: &str = "You are the root worker for one of the owner's tracks. Work on the track below.\n\nFollow the workspace AGENTS.md rules. Never post to Slack, Jira, a pull request or any other outside place without the owner's explicit approval: ask first.";
pub const WORKER_REPORT_RULES: &str = "Reporting: start every answer with exactly one marker line, it is copied to the owner's track card.\n- TRACK-ASK: <one-line question> when you need the owner (a question, a decision, approval to post). Then stop; the owner's answer arrives as your next message.\n- TRACK-REVIEW: <one line, with the PR or result link> when you finished and the owner must review or merge.\n- TRACK-DONE: <one line, with the result link> when you finished and nothing is left for the owner.\n- TRACK-FAILED: <one line> when you cannot continue.";
pub const WORKER_SHORT_REPORT_RULES: &str =
    "Keep every answer under 1500 characters: a longer one is cut at its end.";
pub const WORKER_ALONE_RULES: &str = "Work alone: do not start other agent threads.";
pub const WORKER_TRACK_HEADER: &str = "Track";
pub const WORKER_TITLE_LINE: &str = "Title: {value}";
pub const WORKER_STATUS_LINE: &str = "Status: {value}";
pub const WORKER_NEXT_LINE: &str = "Next step: {value}";
pub const WORKER_REPLY_LINE: &str = "Reply target: {value}";
pub const WORKER_LINKS_HEADER: &str = "Links:";
pub const WORKER_NOTES_HEADER: &str = "Notes:";
pub const WORKER_COMMENT_HEADER: &str = "Owner comment:";
pub const SOURCES_UNCHECKED_TEXT: &str = "Источники не проверены: {reason}";

pub const GITHUB_MERGED_NOTE: &str = "PR смержен {date}";
pub const GITHUB_CLOSED_NOTE: &str = "PR закрыт без мержа";
pub const GITHUB_REVIEWED_NOTE: &str = "ревью оставлено {date}";
