use windows::{
    Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager,
    Win32::System::WinRT::*,
};
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
pub struct Song {
    pub title: String,
    pub artist: String,
}
pub fn read(app_id: &str) -> super::Result<Option<Song>> {
    if app_id.is_empty() {
        return Err("Missing application id".into());
    }
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _apartment = Apartment;
    let manager = Manager::RequestAsync()?.get()?;
    let sessions = manager.GetSessions()?;
    let mut selected = None;
    for i in 0..sessions.Size()? {
        let session = sessions.GetAt(i)?;
        if session.SourceAppUserModelId()?.to_string_lossy() == app_id {
            if selected.is_some() {
                return Err("Ambiguous media sessions".into());
            }
            selected = Some(session);
        }
    }
    let Some(session) = selected else {
        return Ok(None);
    };
    let track = session.TryGetMediaPropertiesAsync()?.get()?;
    Ok(Some(Song {
        title: track.Title()?.to_string_lossy(),
        artist: track.Artist()?.to_string_lossy(),
    }))
}
#[test]
fn absent_id() -> super::Result<()> {
    assert!(read("Bulb.Tests.AbsentSource.0000")?.is_none());
    Ok(())
}
