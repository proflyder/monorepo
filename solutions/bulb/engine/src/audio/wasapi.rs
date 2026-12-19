use super::AudioSource;
use super::bands::{Analyzer, Captured, SampleFormat, decode};
use crate::feed::Input;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::GUID;

const BUFFER_100NS: i64 = 2_000_000;
const TICK: Duration = Duration::from_millis(10);
const RETRY: Duration = Duration::from_secs(2);
const DEVICE_CHECK: Duration = Duration::from_secs(3);
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

pub struct LoopbackSource {
    rx: Receiver<Captured>,
    state: Arc<Mutex<String>>,
}

fn set(state: &Mutex<String>, text: impl Into<String>) {
    if let Ok(mut s) = state.lock() {
        *s = text.into();
    }
}

unsafe fn format_of(fmt: *const WAVEFORMATEX) -> Option<(u32, usize, SampleFormat)> {
    let f = unsafe { fmt.read_unaligned() };
    let float = match f.wFormatTag {
        WAVE_FORMAT_IEEE_FLOAT => true,
        WAVE_FORMAT_EXTENSIBLE => {
            let ext = unsafe { fmt.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned() };
            let sub = ext.SubFormat;
            sub == SUBTYPE_FLOAT
        }
        _ => false,
    };
    let sample = SampleFormat::from_wave(float, f.wBitsPerSample)?;
    Some((f.nSamplesPerSec, usize::from(f.nChannels), sample))
}

fn default_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    unsafe {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as *const _));
        text
    }
}

fn capture(tx: &Sender<Captured>, state: &Mutex<String>) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let started_on = default_id(&enumerator);
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let fmt = unsafe { client.GetMixFormat()? };
    let parsed = unsafe { format_of(fmt) };
    let init = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            BUFFER_100NS,
            0,
            fmt,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(fmt as *const _)) };
    init?;
    let Some((rate, channels, sample)) = parsed else {
        set(state, "system audio: unsupported mix format");
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            -1,
        )));
    };
    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };
    set(state, format!("system audio (WASAPI loopback, {rate} Hz)"));
    let mut analyzer = Analyzer::new(rate);
    let mut samples = Vec::new();
    let mut frames = Vec::new();
    let mut captured = Vec::new();
    let mut checked = Instant::now();
    loop {
        std::thread::sleep(TICK);
        while unsafe { capture.GetNextPacketSize()? } > 0 {
            let mut data = std::ptr::null_mut();
            let mut count = 0u32;
            let mut flags = 0u32;
            unsafe {
                capture.GetBuffer(&raw mut data, &raw mut count, &raw mut flags, None, None)?;
            };
            let n = count as usize;
            if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                analyzer.push_silence(n, &mut frames);
            } else {
                let bytes =
                    unsafe { std::slice::from_raw_parts(data, n * channels * sample.bytes()) };
                decode(bytes, sample, &mut samples);
                analyzer.push_interleaved(&samples, channels, &mut frames);
            }
            unsafe { capture.ReleaseBuffer(count)? };
        }
        analyzer.captured(&mut frames, &mut captured);
        for f in captured.drain(..) {
            if tx.send(f).is_err() {
                unsafe { client.Stop().ok() };
                return Ok(());
            }
        }
        if checked.elapsed() >= DEVICE_CHECK {
            checked = Instant::now();
            if default_id(&enumerator) != started_on {
                unsafe { client.Stop().ok() };
                return Ok(());
            }
        }
    }
}

impl LoopbackSource {
    #[must_use]
    pub fn spawn() -> Self {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new("system audio: starting".to_owned()));
        let st = state.clone();
        std::thread::Builder::new()
            .name("bulb-wasapi".into())
            .spawn(move || {
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok() };
                loop {
                    if let Err(e) = capture(&tx, &st) {
                        set(&st, format!("system audio: {e}"));
                    }
                    std::thread::sleep(RETRY);
                }
            })
            .ok();
        Self { rx, state }
    }
}

impl AudioSource for LoopbackSource {
    fn name(&self) -> &'static str {
        "wasapi"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        for (bands, db) in self.rx.try_iter() {
            out.push(Input::Level(db));
            out.push(Input::Bands(bands));
        }
    }

    fn status(&self) -> String {
        self.state
            .lock()
            .map_or_else(|_| "system audio".into(), |s| s.clone())
    }
}
