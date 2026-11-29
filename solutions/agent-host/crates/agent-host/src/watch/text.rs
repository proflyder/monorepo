pub const RESULT_CONTRACT: &str = "Answer with one JSON object and nothing else, no code fences:\n{\"items\":[{\"key\":\"stable unique id of the item\",\"title\":\"short title\",\"summary\":\"what happened\",\"verdict\":\"your assessment\",\"links\":[{\"label\":\"text\",\"url\":\"https://...\"}],\"status\":\"new|pending|done\",\"followup_due\":\"optional RFC 3339 time of the next check\"}],\"notes\":\"optional remarks for the owner\",\"problems\":[{\"kind\":\"needs_auth|tool_missing|other\",\"detail\":\"what is missing\"}]}\nUse status pending for items that need another check later and done once nothing is left to do. Leave out items whose key is in the seen list unless they are pending. If a tool you need is missing or asks for sign-in, report it in problems instead of guessing.";
pub const NOW_HEADER: &str = "Current time:";
pub const SEEN_HEADER: &str = "Seen item keys (already delivered, do not report them again):";
pub const PENDING_HEADER: &str = "Pending items (re-check each and report its current status):";
pub const FOLLOWUP_HEADER: &str = "Follow-up due for these pending items:";
pub const ITEM_HEADER: &str = "Item:";
pub const OWNER_HEADER: &str = "Owner:";
pub const CONFIRM_RULE: &str = "Do not perform any external write yet. Draft the change, show the draft to the owner and wait for explicit approval in this chat.";

pub const STALE_MARK: &str = "Нет ответа дольше срока, проверьте вручную.";
pub const DONE_MARK: &str = "Готово.";
pub const NOTES_LABEL: &str = "Заметки:";
pub const FAILURE_TEXT: &str = "Наблюдение {watch}: {kind}.\n{detail}";
pub const COMMAND_TEXT: &str = "Наблюдения: список, /watch <id> run — запустить";
pub const NONE_TEXT: &str = "Наблюдений нет.";
pub const LIST_HEADER: &str = "Наблюдения:";
pub const LIST_LINE: &str = "{id} — {title}: последний запуск {last_run}, ожидают {pending}{error}";
pub const LIST_ERROR: &str = ", ошибка: {error}";
pub const NEVER_TEXT: &str = "не было";
pub const USAGE_TEXT: &str = "Использование: /watch или /watch <id> run";
pub const UNKNOWN_TEXT: &str = "Нет наблюдения {id}.";
pub const STARTED_TEXT: &str = "Запускаю наблюдение {id}.";
pub const BUSY_TEXT: &str = "Наблюдение {id} уже выполняется.";
pub const DONE_TEXT: &str = "Наблюдение {id}: новых {delivered}, ожидают {pending}.";
pub const FAILED_TEXT: &str =
    "Наблюдение {id} завершилось с ошибкой, подробности отправлены отдельно.";
pub const ACTION_GONE_TEXT: &str = "Карточка или действие больше не доступны.";
pub const ACTION_STARTED_TEXT: &str = "Выполняю: {label}";

pub const KIND_RUNNER: &str = "ошибка исполнителя";
pub const KIND_TIMEOUT: &str = "таймаут";
pub const KIND_UNPARSABLE: &str = "ответ не разобран как JSON";
pub const KIND_NEEDS_AUTH: &str = "нужен вход";
pub const KIND_TOOL_MISSING: &str = "нет инструмента";
pub const KIND_OTHER: &str = "проблема";
