use std::sync::Arc;

use home_chat::model::ErrorKey;
use home_chat::palette::{Command, CommandList, CommandOption, HeaderResponse};

use crate::host::Host;

pub const RUN_COMMAND: &str = "run";
pub const SYNC_COMMAND: &str = "sync";
pub const NEW_COMMAND: &str = "new";
pub const CHATS_COMMAND: &str = "chats";
pub const RUN_DESCRIPTION: &str = "Запустить наблюдение";
pub const RUN_ARGS: &str = "[наблюдение]";
pub const SYNC_DESCRIPTION: &str = "Синхронизировать треки";
pub const NEW_DESCRIPTION: &str = "Новый чат";
pub const CHATS_DESCRIPTION: &str = "Список чатов";

fn known_session(chat: &home_chat::Chat, session: &str) -> Result<(), ErrorKey> {
    chat.session(session).map(|_| ())
}

#[must_use]
pub fn command_list(host: &Host, session: &str) -> CommandList {
    let watches = host.watches.get();
    let run = watches.map(|watches| {
        let mut options: Vec<CommandOption> = watches
            .configs()
            .iter()
            .map(|watch| CommandOption {
                value: watch.id.clone(),
                label: watch.session_title.clone(),
                next_run: watches
                    .header(&watch.own_session())
                    .and_then(|header| header.next_run),
            })
            .collect();
        options.sort_by_key(|option| {
            watches
                .owner_of(session)
                .is_none_or(|owner| owner.id != option.value)
        });
        Command::new(RUN_COMMAND, RUN_DESCRIPTION).with_args(RUN_ARGS, options)
    });
    let sync = host
        .tracks
        .get()
        .map(|_| Command::new(SYNC_COMMAND, SYNC_DESCRIPTION));
    let commands = run
        .into_iter()
        .chain(sync)
        .chain([
            Command::new(NEW_COMMAND, NEW_DESCRIPTION),
            Command::new(CHATS_COMMAND, CHATS_DESCRIPTION),
        ])
        .collect();
    CommandList { commands }
}

pub fn commands(
    host: &Host,
    chat: &home_chat::Chat,
    session: &str,
) -> Result<CommandList, ErrorKey> {
    known_session(chat, session)?;
    Ok(command_list(host, session))
}

pub fn header(
    host: &Arc<Host>,
    chat: &home_chat::Chat,
    session: &str,
) -> Result<HeaderResponse, ErrorKey> {
    known_session(chat, session)?;
    let watch = host
        .watches
        .get()
        .and_then(|watches| watches.header(session));
    let tracks = host
        .tracks
        .get()
        .filter(|_| session == crate::tracks::SESSION)
        .map(|tracks| tracks.header());
    Ok(HeaderResponse {
        header: watch.or(tracks),
    })
}
