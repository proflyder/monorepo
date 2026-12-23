use super::Result;
use std::{
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{imp, implement, Interface, HRESULT, PROPVARIANT},
    Win32::{
        Foundation::*,
        Media::Audio::*,
        System::{Com::*, Threading::*, Variant::VT_BLOB},
    },
};

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
    fn ActivateCompleted(
        &self,
        _: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
unsafe fn activate(pid: u32) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let mut raw: imp::PROPVARIANT = std::mem::zeroed();
    raw.Anonymous.Anonymous.vt = VT_BLOB.0;
    raw.Anonymous.Anonymous.Anonymous.blob = imp::BLOB {
        cbSize: std::mem::size_of_val(&params) as u32,
        pBlobData: std::ptr::addr_of_mut!(params).cast(),
    };
    let args = std::mem::ManuallyDrop::new(PROPVARIANT::from_raw(raw));
    let (tx, rx) = mpsc::channel();
    let callback: IActivateAudioInterfaceCompletionHandler = Completion(tx).into();
    let operation = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(&*args),
        &callback,
    )?;
    rx.recv_timeout(Duration::from_secs(8))?;
    let mut hr = HRESULT::default();
    let mut obj = None;
    operation.GetActivateResult(&mut hr, &mut obj)?;
    hr.ok()?;
    let client: IAudioClient = obj.ok_or("No loopback client")?.cast()?;
    let fmt = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 2,
        nSamplesPerSec: 48000,
        nAvgBytesPerSec: 192000,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        200000,
        0,
        &fmt,
        None,
    )?;
    Ok(client)
}
type Snapshot = (bulb::Scene, u64, Instant);
pub struct Input {
    state: Arc<Mutex<Snapshot>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Input {
    pub fn new(pid: u32) -> Result<Self> {
        if pid == 0 {
            return Err("Specify a nonzero PID".into());
        }
        let (stop, quit) = mpsc::channel();
        let (tx, ready) = mpsc::channel();
        let state = Arc::new(Mutex::new((bulb::Scene::new(), 0, Instant::now())));
        let shared = state.clone();
        let worker = thread::spawn(move || {
            if let Err(e) = unsafe { capture(pid, shared, quit, &tx) } {
                if tx.send(Err(e.to_string())).is_err() {
                    eprintln!("Loopback: {e}")
                }
            }
        });
        ready.recv_timeout(Duration::from_secs(10))??;
        Ok(Self {
            state,
            stop,
            worker: Some(worker),
        })
    }
    pub fn sample(&self, aspect: f32) -> Result<[f32; 64]> {
        if self.worker.as_ref().unwrap().is_finished() {
            return Err("Selected audio process or capture ended".into());
        }
        let (scene, tick, at) = *self.state.lock().unwrap();
        Ok(scene.sample(
            (f64::from(tick) * 0.01 - 0.01 + at.elapsed().as_secs_f64().min(0.01)).max(0.),
            aspect,
        ))
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = self.worker.take().unwrap().join();
    }
}
unsafe fn capture(
    pid: u32,
    state: Arc<Mutex<Snapshot>>,
    quit: mpsc::Receiver<()>,
    ready: &mpsc::Sender<std::result::Result<(), String>>,
) -> Result<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    let _com = Apartment;
    let process = Process(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?);
    let client = activate(pid)?;
    let reader: IAudioCaptureClient = client.GetService()?;
    let mut dsp = bulb::audio::Analyzer::new(48000);
    let mut scene = bulb::Scene::new();
    let mut tick = 0;
    let mut next_idle = Instant::now() + Duration::from_millis(40);
    client.Start()?;
    ready.send(Ok(()))?;
    while matches!(
        quit.recv_timeout(Duration::from_millis(5)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        if WaitForSingleObject(process.0, 0) != WAIT_TIMEOUT {
            break;
        }
        while reader.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            next_idle = Instant::now() + Duration::from_millis(40);
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
            for i in 0..frames as usize {
                let (l, r) = if silent {
                    (0., 0.)
                } else {
                    let ptr = data.cast::<i16>().add(2 * i);
                    (
                        ptr.read_unaligned() as f32 / 32768.,
                        ptr.add(1).read_unaligned() as f32 / 32768.,
                    )
                };
                if let Some(v) = dsp.push(l, r) {
                    scene.push_level(v, dsp.level());
                    tick += 1;
                    *state.lock().unwrap() = (scene, tick, Instant::now());
                }
            }
            reader.ReleaseBuffer(frames)?;
        }
        let now = Instant::now();
        if now >= next_idle {
            for _ in 0..480 {
                if let Some(v) = dsp.push(0., 0.) {
                    scene.push_level(v, 0.);
                    tick += 1;
                    *state.lock().unwrap() = (scene, tick, now);
                }
            }
            next_idle = std::cmp::max(next_idle + Duration::from_millis(10), now);
        }
    }
    client.Stop()?;
    Ok(())
}
#[test]
fn own_process_only() -> Result<()> {
    let source = Input::new(std::process::id())?;
    thread::sleep(Duration::from_millis(200));
    let pose = source.sample(1.)?;
    thread::sleep(Duration::from_millis(100));
    let later = source.sample(1.)?;
    assert!(later[1] > pose[1] && later[2] == 0.01);
    assert_eq!(pose[4..8], [0.; 4]);
    Ok(())
}

#[test]
#[ignore = "silent subprocess used by isolation"]
fn silent_peer() {
    thread::sleep(Duration::from_secs(4));
}

#[test]
#[ignore = "plays 0.65 s of a quiet 110 Hz test tone"]
fn isolation() -> Result<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let mut peer = std::process::Command::new(std::env::current_exe()?)
        .args(["--ignored", "--exact", "loopback::silent_peer"])
        .spawn()?;
    let other = Input::new(peer.id())?;
    let own = Input::new(std::process::id())?;
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("Missing audio output")?;
    let config: cpal::StreamConfig = device.default_output_config()?.into();
    let channels = config.channels as usize;
    let step = std::f32::consts::TAU * 110. / config.sample_rate.0 as f32;
    let mut phase = 0.;
    let volume = Arc::new(std::sync::atomic::AtomicU32::new(100));
    let source_gain = volume.clone();
    let stream = device.build_output_stream(
        &config,
        move |a: &mut [f32], _| {
            let gain = source_gain.load(std::sync::atomic::Ordering::Relaxed) as f32 * 0.01;
            for frame in a.chunks_exact_mut(channels) {
                phase += step;
                frame.fill(0.005 * gain * phase.sin())
            }
        },
        |e| eprintln!("{e}"),
        None,
    )?;
    stream.play()?;
    thread::sleep(Duration::from_millis(650));
    let a = own.sample(1.)?[4];
    let b = other.sample(1.)?[4];
    let high = own.sample(1.)?[2];
    volume.store(25, std::sync::atomic::Ordering::Relaxed);
    thread::sleep(Duration::from_millis(550));
    let low = own.sample(1.)?[2];
    volume.store(0, std::sync::atomic::Ordering::Relaxed);
    thread::sleep(Duration::from_millis(1400));
    let silent = own.sample(1.)?[2];
    println!("Process drive 100/25/0 = {high} {low} {silent}");
    assert!(high > low && low > silent && (0.01..0.02).contains(&silent));
    drop(stream);
    drop(own);
    drop(other);
    peer.wait()?;
    println!("110Hz own={a} peer={b}");
    assert!(a > 0.3 && b < 0.01);
    Ok(())
}
