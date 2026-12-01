pub const RESULT_CONTRACT: &str = "Reply with one JSON object only, omit empty fields: {\"items\":[{\"key\":\"stable id\",\"title\":\"\",\"summary\":\"\",\"verdict\":\"\",\"links\":[{\"label\":\"\",\"url\":\"\"}],\"status\":\"new|pending|done\",\"followup_due\":\"RFC3339\",\"reply\":{\"target\":\"where to answer\",\"label\":\"short place name without ids, e.g. DM or #channel\",\"draft\":\"proposed answer text\"}}],\"notes\":\"\",\"problems\":[{\"kind\":\"needs_auth|tool_missing|other\",\"detail\":\"\"}],\"cursor\":\"read position for the next run\",\"cache\":{\"name\":{\"value\":null,\"expires_at\":\"RFC3339\"}},\"sleep_until\":\"RFC3339\"}. Report only new items and the pending keys from state; due keys need a fresh status. Read only data after cursor. Cache facts you would re-read, expiring when they stop being true. Set sleep_until when nothing can change before then. Missing tools or sign-in go to problems. summary may use **bold**, _italic_, `code`, [text](https://url), \"- \" bullets and blank lines between sections.";
pub const SESSION_NOTE: &str = "This chat is the pinned session of the scheduled watch \"{id}\" ({title}). Its results arrive here as cards. If the owner asks for a fresh result, call the watch_run tool with id \"{id}\" (the owner can also type /run {id}) instead of producing the result yourself. Otherwise answer about the items in plain prose. Never print JSON, the watch reply contract or raw item data.";
pub const SHARED_SESSION_NOTE: &str = "The scheduled watch \"{id}\" ({title}) also posts its results into this chat as cards. If the owner asks to refresh them, call the watch_run tool with id \"{id}\" (the owner can also type /run {id}). Never print the watch reply contract or raw item JSON.";
pub const SESSION_NOTE_RECENT: &str = "Recent items:";
pub const CARD_SEPARATOR: &str = "\n\n";
pub const STATE_HEADER: &str = "State:";
pub const ITEM_HEADER: &str = "Item:";
pub const OWNER_HEADER: &str = "Owner:";
pub const CONFIRM_RULE: &str = "Do not perform any external write yet. Draft the change, show the draft to the owner and wait for explicit approval in this chat.";

pub const STALE_MARK: &str = "Нет ответа дольше срока, проверьте вручную.";
pub const DONE_MARK: &str = "Готово.";
pub const LINKS_LABEL: &str = "Ссылки:";
pub const NOTES_LABEL: &str = "Заметки:";
pub const FAILURE_TEXT: &str = "Наблюдение {watch}: {kind}.\n{detail}";
pub const COMMAND_TEXT: &str = "Наблюдения: список, /watch <id> run — запустить";
pub const NONE_TEXT: &str = "Наблюдений нет.";
pub const LIST_HEADER: &str = "Наблюдения:";
pub const LIST_LINE: &str = "{id} — {title}: последний запуск {last_run}, ожидают {pending}{error}";
pub const LIST_ERROR: &str = ", ошибка: {error}";
pub const NEVER_TEXT: &str = "не было";
pub const RUN_COMMAND_TEXT: &str = "Запустить наблюдение: /run <id>, без id — список";
pub const RUN_LIST_HEADER: &str = "Наблюдения:";
pub const RUN_LIST_LINE: &str = "{id} — {title}: следующий запуск {next_run}";
pub const RUN_USAGE_TEXT: &str = "Запуск: /run <id>";
pub const RUNNING_NOW_TEXT: &str = "выполняется сейчас";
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

pub const REPLY_LABEL: &str = "**Ответ** в {target}:";
pub const REPLY_DM: &str = "DM";
pub const REPLY_THREAD: &str = "тред в {channel}";
pub const REPLY_SOMEWHERE: &str = "чат";
pub const SEND_LABEL: &str = "Отправить";
pub const EDIT_LABEL: &str = "Изменить";
pub const SKIP_LABEL: &str = "Не отвечать";
pub const PROMOTE_LABEL: &str = "В трек";
pub const EDIT_PROMPT_TEXT: &str =
    "Пришлите новый текст ответа ответом на это сообщение или на карточку.";
pub const SKIPPED_TEXT: &str = "Ответ не отправляется.";
pub const CLOSED_REPLY_TEXT: &str = "Ответ уже отправлен или отменён.";
pub const DRAFT_UPDATED_MARK: &str = "Черновик ответа обновлён.";
pub const SEND_RULE: &str = "The owner pressed Send. Post the text below to the target exactly as given, once, with the messaging tool. Do not change, shorten or extend it and do not call any other write tool. Answer with one line: sent, or the error.";
pub const SEND_LABEL_STARTED: &str = "Отправка ответа";
