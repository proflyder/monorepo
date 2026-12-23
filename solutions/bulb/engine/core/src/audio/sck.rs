use super::AudioSource;
use super::bands::{Analyzer, Captured, Frame};
use super::permission::{ChangeLog, Probe};
use crate::feed::Input;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList};
use objc2_core_media::{
    CMBlockBuffer, CMSampleBuffer, CMTime, CMTimeFlags,
    kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
    SCStreamOutput, SCStreamOutputType,
};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub const RATE: u32 = 48_000;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

#[repr(C)]
struct StereoList {
    count: u32,
    buffers: [AudioBuffer; 2],
}

struct Health {
    text: Mutex<String>,
    alive: AtomicBool,
}

impl Health {
    fn new(text: &str) -> Self {
        Self {
            text: Mutex::new(text.into()),
            alive: AtomicBool::new(true),
        }
    }

    fn set(&self, text: impl Into<String>) {
        if let Ok(mut t) = self.text.lock() {
            *t = text.into();
        }
    }

    fn fail(&self, text: impl std::fmt::Display) {
        self.set(format!("system audio: {text}"));
        self.alive.store(false, Ordering::SeqCst);
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn text(&self) -> String {
        self.text
            .lock()
            .map_or_else(|_| "system audio".into(), |t| t.clone())
    }
}

struct Running {
    stream: Retained<SCStream>,
    output: Retained<Output>,
}

unsafe impl Send for Running {}

impl Running {
    fn stop(self) {
        let stream = self.stream.clone();
        let held = Mutex::new(Some(self));
        let done = RcBlock::new(move |_: *mut NSError| {
            if let Some(running) = held.lock().ok().and_then(|mut h| h.take()) {
                drop((running.stream, running.output));
            }
        });
        unsafe { stream.stopCaptureWithCompletionHandler(Some(&done)) };
    }
}

#[derive(Default)]
struct Slot {
    closed: bool,
    running: Option<Running>,
}

impl Slot {
    fn hold(&mut self, running: Running) {
        if self.closed {
            running.stop();
        } else {
            self.running = Some(running);
        }
    }

    fn close(&mut self) {
        self.closed = true;
        if let Some(running) = self.running.take() {
            running.stop();
        }
    }
}

pub struct Ivars {
    health: Arc<Health>,
    analyzer: Mutex<Analyzer>,
    tx: Mutex<Sender<Captured>>,
    scratch: Mutex<Vec<Frame>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "BulbEngineAudioOutput"]
    #[ivars = Ivars]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(
            &self,
            _stream: &SCStream,
            buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind == SCStreamOutputType::Audio {
                self.consume(buffer);
            }
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            self.ivars().health.fail(error.localizedDescription());
        }
    }
);

impl Output {
    fn create(tx: Sender<Captured>, health: Arc<Health>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars {
            health,
            analyzer: Mutex::new(Analyzer::new(RATE)),
            tx: Mutex::new(tx),
            scratch: Mutex::new(Vec::new()),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn consume(&self, buffer: &CMSampleBuffer) {
        let mut list = StereoList {
            count: 0,
            buffers: [AudioBuffer {
                mNumberChannels: 0,
                mDataByteSize: 0,
                mData: std::ptr::null_mut(),
            }; 2],
        };
        let mut block: *mut CMBlockBuffer = std::ptr::null_mut();
        let status = unsafe {
            buffer.audio_buffer_list_with_retained_block_buffer(
                std::ptr::null_mut(),
                (&raw mut list).cast::<AudioBufferList>(),
                size_of::<StereoList>(),
                None,
                None,
                kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
                &raw mut block,
            )
        };
        if status != 0 {
            return;
        }
        let slice = |b: &AudioBuffer| -> &[f32] {
            if b.mData.is_null() {
                return &[];
            }
            unsafe {
                std::slice::from_raw_parts(
                    b.mData.cast::<f32>(),
                    b.mDataByteSize as usize / size_of::<f32>(),
                )
            }
        };
        let ivars = self.ivars();
        if let (Ok(mut analyzer), Ok(mut out)) = (ivars.analyzer.lock(), ivars.scratch.lock()) {
            match list.count {
                0 => {}
                1 => {
                    let b = &list.buffers[0];
                    analyzer.push_interleaved(
                        slice(b),
                        b.mNumberChannels.max(1) as usize,
                        &mut out,
                    );
                }
                _ => {
                    analyzer.push_planar(
                        slice(&list.buffers[0]),
                        slice(&list.buffers[1]),
                        &mut out,
                    );
                }
            }
            let mut captured = Vec::with_capacity(out.len());
            analyzer.captured(&mut out, &mut captured);
            if let Ok(tx) = ivars.tx.lock() {
                for frame in captured {
                    tx.send(frame).ok();
                }
            }
        }
        if !block.is_null() {
            unsafe { CFRelease(block.cast_const().cast()) };
        }
    }
}

pub struct ScreenCaptureSource {
    rx: Receiver<Captured>,
    health: Arc<Health>,
    slot: Arc<Mutex<Slot>>,
}

impl Drop for ScreenCaptureSource {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.close();
        }
    }
}

fn describe(error: *mut NSError) -> String {
    if error.is_null() {
        return "unknown error".into();
    }
    unsafe { (*error).localizedDescription() }.to_string()
}

fn start(
    content: &SCShareableContent,
    output: Retained<Output>,
    health: &Arc<Health>,
) -> Result<Running, String> {
    let displays = unsafe { content.displays() };
    let display = displays.firstObject().ok_or("no display")?;
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::new(),
        )
    };
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setCapturesAudio(true);
        config.setSampleRate(RATE as isize);
        config.setChannelCount(2);
        config.setExcludesCurrentProcessAudio(true);
        config.setWidth(2);
        config.setHeight(2);
        config.setQueueDepth(3);
        config.setMinimumFrameInterval(CMTime {
            value: 1,
            timescale: 1,
            flags: CMTimeFlags(1),
            epoch: 0,
        });
    }
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*output)),
        )
    };
    let queue = DispatchQueue::new("home.bulb.audio", None);
    let proto = ProtocolObject::from_ref(&*output);
    for kind in [SCStreamOutputType::Audio, SCStreamOutputType::Screen] {
        unsafe { stream.addStreamOutput_type_sampleHandlerQueue_error(proto, kind, Some(&queue)) }
            .map_err(|e| e.localizedDescription().to_string())?;
    }
    let started = health.clone();
    let done = RcBlock::new(move |error: *mut NSError| {
        if error.is_null() {
            started.set("system audio (ScreenCaptureKit)");
        } else {
            started.fail(describe(error));
        }
    });
    unsafe { stream.startCaptureWithCompletionHandler(Some(&done)) };
    Ok(Running { stream, output })
}

pub const NEEDS_PERMISSION: &str = "system audio needs Screen & System Audio Recording permission (System Settings, Privacy & Security); capture starts within seconds of granting it";

fn probe_from(content: *mut SCShareableContent, error: *mut NSError) -> Probe {
    if !content.is_null() {
        return Probe::Granted;
    }
    if error.is_null() {
        return Probe::Denied {
            domain: "none".into(),
            code: 0,
            message: "no content and no error".into(),
        };
    }
    let error = unsafe { &*error };
    Probe::Denied {
        domain: error.domain().to_string(),
        code: error.code(),
        message: error.localizedDescription().to_string(),
    }
}

pub struct ShareableContentGate {
    result: Arc<Mutex<Probe>>,
    inflight: Arc<AtomicBool>,
    log: ChangeLog,
}

impl ShareableContentGate {
    #[must_use]
    pub fn new() -> Self {
        Self {
            result: Arc::new(Mutex::new(Probe::Pending)),
            inflight: Arc::new(AtomicBool::new(false)),
            log: ChangeLog::default(),
        }
    }

    fn launch(&self) {
        if self.inflight.swap(true, Ordering::SeqCst) {
            return;
        }
        let result = self.result.clone();
        let inflight = self.inflight.clone();
        let handler = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| {
                if let Ok(mut r) = result.lock() {
                    *r = probe_from(content, error);
                }
                inflight.store(false, Ordering::SeqCst);
            },
        );
        unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    }

    pub fn check(&mut self) -> bool {
        self.launch();
        let probe = self.result.lock().map_or(Probe::Pending, |r| r.clone());
        if let Some(line) = self.log.note(&probe) {
            crate::logfile::info(&line);
        }
        probe.granted()
    }
}

impl Default for ShareableContentGate {
    fn default() -> Self {
        Self::new()
    }
}

#[must_use]
pub fn screen_capture_allowed() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[must_use]
pub fn request_access(ask: super::permission::Ask) -> bool {
    let granted = screen_capture_allowed();
    super::permission::request_if_needed(ask, granted, || {
        crate::logfile::info("requesting Screen & System Audio Recording permission");
        unsafe { CGRequestScreenCaptureAccess() };
    });
    granted
}

#[must_use]
pub fn system_audio(ask: super::permission::Ask) -> Box<dyn AudioSource> {
    if !request_access(ask) {
        crate::logfile::info("CGPreflightScreenCaptureAccess says no; probing ScreenCaptureKit");
    }
    let mut gate = ShareableContentGate::new();
    Box::new(super::permission::AwaitPermission::new(
        move || gate.check(),
        || ScreenCaptureSource::spawn().map(|s| Box::new(s) as Box<dyn AudioSource>),
        super::permission::RECHECK,
        NEEDS_PERMISSION,
    ))
}

impl ScreenCaptureSource {
    pub fn spawn() -> Result<Self, String> {
        let (tx, rx) = channel();
        let health = Arc::new(Health::new("system audio: starting"));
        let slot = Arc::new(Mutex::new(Slot::default()));
        let output = Output::create(tx, health.clone());
        let shared = Mutex::new(Some(output));
        let (state, held) = (health.clone(), slot.clone());
        let handler = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| {
                let Some(output) = shared.lock().ok().and_then(|mut o| o.take()) else {
                    return;
                };
                if content.is_null() {
                    state.fail(describe(error));
                    return;
                }
                match start(unsafe { &*content }, output, &state) {
                    Ok(running) => {
                        if let Ok(mut slot) = held.lock() {
                            slot.hold(running);
                        }
                    }
                    Err(e) => state.fail(e),
                }
            },
        );
        unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
        Ok(Self { rx, health, slot })
    }
}

impl AudioSource for ScreenCaptureSource {
    fn name(&self) -> &'static str {
        "screencapturekit"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        for (bands, db) in self.rx.try_iter() {
            out.push(Input::Level(db));
            out.push(Input::Bands(bands));
        }
    }

    fn status(&self) -> String {
        self.health.text()
    }

    fn alive(&self) -> bool {
        self.health.alive()
    }
}
