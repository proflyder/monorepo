use hub_connector::approval::{Consent, Prompt};
use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_DEFBUTTON2, MB_ICONQUESTION, MB_OKCANCEL, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
};
use windows::core::{HSTRING, w};

#[derive(Clone, Copy, Debug, Default)]
pub struct MessageConsent;

impl Consent for MessageConsent {
    async fn confirm(&self, prompt: Prompt<'_>) -> bool {
        let text = prompt.to_string();
        tokio::task::spawn_blocking(move || asked(&text))
            .await
            .unwrap_or(false)
    }
}

fn asked(text: &str) -> bool {
    let style = MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND;
    let answer = unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Agent hub"), style) };
    answer == IDOK
}
