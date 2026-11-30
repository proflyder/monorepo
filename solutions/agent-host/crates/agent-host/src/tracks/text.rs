pub const COMMAND_TEXT: &str = "Треки: сводка и карточки открытых";
pub const NONE_TEXT: &str = "Треки не настроены.";
pub const EMPTY_TEXT: &str = "Открытых треков нет.";
pub const SUMMARY_HEADER: &str = "Треки: открытых {count}";
pub const WAITING_ME: &str = "Ждут меня";
pub const WAITING_OTHERS: &str = "Ждут других";
pub const IN_PROGRESS: &str = "В работе";
pub const DONE: &str = "Закрыт";
pub const STATUS_LINE: &str = "Статус: {status}";
pub const NEXT_LINE: &str = "Следующий шаг: {next}";
pub const UPDATED_LINE: &str = "Обновлён: {updated}";
pub const MORE_TEXT: &str = "Ещё {count} без карточек: /sync показывает первые {shown}.";

pub const REFRESH_LABEL: &str = "Обновить";
pub const NEXT_LABEL: &str = "Следующий шаг";
pub const CLOSE_LABEL: &str = "Закрыть";
pub const PROPOSE_LABEL: &str = "Предложить ответ";
pub const CLOSED_TEXT: &str = "Трек {id} закрыт.";
pub const PROMOTED_TEXT: &str = "Трек {id} создан.";
pub const ABSORBED_NOTE: &str = "{source}: {title}";
pub const PROMOTED_NOTE: &str = "Из наблюдения {source}";

pub const TRACK_HEADER: &str = "Track:";
pub const OWNER_HEADER: &str = "Owner:";
pub const REFRESH_PROMPT: &str = "Refresh this track: check its sources and links for news, then save what changed with track_upsert or track_note (status, next_step). Answer in two short lines.";
pub const NEXT_PROMPT: &str = "Work out the next concrete step for this track and save it with track_upsert next_step. Answer in one line.";
pub const PROPOSE_PROMPT: &str = "Draft the reply the owner should send for this track and save it with track_upsert reply {target, draft}. Do not send anything: the owner gets a card with a Send button.";
pub const REPLY_CONTEXT: &str = "The owner replied to this track's card. Continue the track; save changes with the track tools.";
