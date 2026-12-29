use super::{Backend, Hal, Plane, Ring, Route, StreamFormat};
use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectPropertySelector, CATapDescription, CATapMuteBehavior,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioDevicePropertyNominalSampleRate, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyProcessObjectList, kAudioHardwarePropertyTranslatePIDToProcessObject,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
    kAudioObjectUnknown, kAudioProcessPropertyIsRunningOutput, kAudioSubTapUIDKey,
    kAudioTapPropertyFormat, kAudioTapPropertyUID,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
    kAudioFormatFlagIsFloat, kAudioFormatLinearPCM,
};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSProcessInfo, NSString};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const NAME: &str = "Bulb system audio";
const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

type CreateTap = unsafe extern "C-unwind" fn(*const CATapDescription, *mut AudioObjectID) -> i32;
type DestroyTap = unsafe extern "C-unwind" fn(AudioObjectID) -> i32;

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

fn symbol(name: &CStr) -> Result<NonNull<c_void>, String> {
    let default_handle = std::ptr::without_provenance_mut(usize::MAX - 1);
    NonNull::new(unsafe { dlsym(default_handle, name.as_ptr()) })
        .ok_or_else(|| format!("{} is missing", name.to_string_lossy()))
}

#[must_use]
pub fn backend() -> Backend {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    Backend::for_version(version.majorVersion, version.minorVersion)
}

fn check(what: &str, status: i32) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("{what} failed with {status}"))
    }
}

fn log_failure(what: &str, status: i32) {
    if let Err(e) = check(what, status) {
        crate::logfile::info(&format!("system audio: {e}"));
    }
}

const fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

unsafe fn property<T>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    mut value: T,
) -> Option<T> {
    let mut size = size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address(selector)),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

fn own_process() -> AudioObjectID {
    let pid = std::process::id().cast_signed();
    let mut object = kAudioObjectUnknown;
    let mut size = size_of::<AudioObjectID>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            NonNull::from(&address(kAudioHardwarePropertyTranslatePIDToProcessObject)),
            size_of::<i32>() as u32,
            (&raw const pid).cast(),
            NonNull::from(&mut size),
            NonNull::from(&mut object).cast(),
        )
    };
    if status == 0 {
        object
    } else {
        kAudioObjectUnknown
    }
}

fn processes() -> Vec<AudioObjectID> {
    let list = address(kAudioHardwarePropertyProcessObjectList);
    let mut size = 0u32;
    let known = unsafe {
        AudioObjectGetPropertyDataSize(
            SYSTEM,
            NonNull::from(&list),
            0,
            null(),
            NonNull::from(&mut size),
        )
    };
    let mut ids = vec![kAudioObjectUnknown; size as usize / size_of::<AudioObjectID>()];
    if known != 0 || ids.is_empty() {
        return Vec::new();
    }
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            NonNull::from(&list),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut ids[..]).cast(),
        )
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / size_of::<AudioObjectID>());
    ids
}

fn tap_uid(tap: AudioObjectID) -> Result<CFRetained<CFString>, String> {
    unsafe { property::<*mut CFString>(tap, kAudioTapPropertyUID, null_mut()) }
        .and_then(NonNull::new)
        .map(|uid| unsafe { CFRetained::from_raw(uid) })
        .ok_or_else(|| "the tap has no UID".into())
}

fn aggregate_description(tap: &CFString) -> CFRetained<CFDictionary<CFString, CFType>> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let key = |k: &CStr| CFString::from_str(&k.to_string_lossy());
    let sub_tap =
        CFDictionary::<CFString, CFType>::from_slices(&[&key(kAudioSubTapUIDKey)], &[tap]);
    let taps = CFArray::from_retained_objects(&[sub_tap]);
    let uid = CFString::from_str(&format!(
        "home.bulb.engine.tap.{}.{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    CFDictionary::from_slices(
        &[
            &key(kAudioAggregateDeviceNameKey),
            &key(kAudioAggregateDeviceUIDKey),
            &key(kAudioAggregateDeviceIsPrivateKey),
            &key(kAudioAggregateDeviceTapListKey),
        ],
        &[
            &CFString::from_str(NAME),
            &uid,
            &CFNumber::new_i32(1),
            taps.as_opaque(),
        ],
    )
}

unsafe fn plane<'a>(buffer: &AudioBuffer) -> Plane<'a> {
    let samples = if buffer.mData.is_null() {
        &[]
    } else {
        unsafe {
            std::slice::from_raw_parts(
                buffer.mData.cast::<f32>(),
                buffer.mDataByteSize as usize / size_of::<f32>(),
            )
        }
    };
    Plane {
        samples,
        channels: buffer.mNumberChannels as usize,
    }
}

unsafe extern "C-unwind" fn on_audio(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    ring: *mut c_void,
) -> i32 {
    let list = input.as_ptr();
    unsafe {
        let ring = &*ring.cast_const().cast::<Ring>();
        let first = (&raw const (*list).mBuffers).cast::<AudioBuffer>();
        match (*list).mNumberBuffers {
            0 => {}
            1 => ring.push(plane(&*first), None),
            _ => ring.push(plane(&*first), Some(plane(&*first.add(1)))),
        }
    }
    0
}

pub struct IoProc {
    id: AudioDeviceIOProcID,
    ring: *const Ring,
}

pub struct CoreAudio;

impl Hal for CoreAudio {
    type Io = IoProc;

    fn route(&self) -> Route {
        let device = unsafe {
            property(
                SYSTEM,
                kAudioHardwarePropertyDefaultOutputDevice,
                kAudioObjectUnknown,
            )
        }
        .unwrap_or(kAudioObjectUnknown);
        let rate = unsafe { property(device, kAudioDevicePropertyNominalSampleRate, 0f64) };
        Route {
            device,
            rate: rate.unwrap_or(0.).round() as u32,
        }
    }

    fn others_playing(&self) -> bool {
        let own = own_process();
        processes().into_iter().filter(|&p| p != own).any(|p| {
            unsafe { property(p, kAudioProcessPropertyIsRunningOutput, 0u32) }
                .is_some_and(|running| running != 0)
        })
    }

    fn create_tap(&self) -> Result<u32, String> {
        let entry = symbol(c"AudioHardwareCreateProcessTap")?;
        let create = unsafe { std::mem::transmute::<NonNull<c_void>, CreateTap>(entry) };
        autoreleasepool(|_| {
            let excluded: Vec<_> = Some(own_process())
                .filter(|&p| p != kAudioObjectUnknown)
                .map(NSNumber::new_u32)
                .into_iter()
                .collect();
            let mut tap = kAudioObjectUnknown;
            let status = unsafe {
                let description = CATapDescription::initStereoGlobalTapButExcludeProcesses(
                    CATapDescription::alloc(),
                    &NSArray::from_retained_slice(&excluded),
                );
                description.setName(&NSString::from_str(NAME));
                description.setPrivate(true);
                description.setMuteBehavior(CATapMuteBehavior::Unmuted);
                create(&raw const *description, &raw mut tap)
            };
            check("creating the audio tap", status)?;
            if tap == kAudioObjectUnknown {
                return Err("creating the audio tap gave no object".into());
            }
            Ok(tap)
        })
    }

    fn tap_rate(&self, tap: u32) -> Result<u32, String> {
        let empty = AudioStreamBasicDescription {
            mSampleRate: 0.,
            mFormatID: 0,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 0,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 0,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let format = unsafe { property(tap, kAudioTapPropertyFormat, empty) }
            .ok_or("the tap format cannot be read")?;
        StreamFormat {
            rate: format.mSampleRate,
            channels: format.mChannelsPerFrame,
            bits: format.mBitsPerChannel,
            linear_pcm: format.mFormatID == kAudioFormatLinearPCM,
            float: format.mFormatFlags & kAudioFormatFlagIsFloat != 0,
        }
        .sample_rate()
    }

    fn create_device(&self, tap: u32) -> Result<u32, String> {
        let description = aggregate_description(&*tap_uid(tap)?);
        let mut device = kAudioObjectUnknown;
        check("creating the aggregate device", unsafe {
            AudioHardwareCreateAggregateDevice(description.as_opaque(), NonNull::from(&mut device))
        })?;
        Ok(device)
    }

    fn create_io(&self, device: u32, ring: &Arc<Ring>) -> Result<IoProc, String> {
        let ring = Arc::into_raw(ring.clone());
        let mut id: AudioDeviceIOProcID = None;
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                device,
                Some(on_audio),
                ring.cast_mut().cast(),
                NonNull::from(&mut id),
            )
        };
        check("registering the audio callback", status)
            .inspect_err(|_| drop(unsafe { Arc::from_raw(ring) }))?;
        Ok(IoProc { id, ring })
    }

    fn start(&self, device: u32, io: &IoProc) -> Result<(), String> {
        check("starting the capture", unsafe {
            AudioDeviceStart(device, io.id)
        })
    }

    fn stop(&self, device: u32, io: &IoProc) {
        log_failure("stopping the capture", unsafe {
            AudioDeviceStop(device, io.id)
        });
    }

    fn destroy_io(&self, device: u32, io: IoProc) {
        let status = unsafe { AudioDeviceDestroyIOProcID(device, io.id) };
        log_failure("removing the audio callback", status);
        if status == 0 {
            drop(unsafe { Arc::from_raw(io.ring) });
        }
    }

    fn destroy_device(&self, device: u32) {
        log_failure("removing the aggregate device", unsafe {
            AudioHardwareDestroyAggregateDevice(device)
        });
    }

    fn destroy_tap(&self, tap: u32) {
        let status = symbol(c"AudioHardwareDestroyProcessTap")
            .map(|entry| unsafe { std::mem::transmute::<NonNull<c_void>, DestroyTap>(entry)(tap) });
        log_failure("removing the audio tap", status.unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aggregate_device_is_private_and_holds_only_the_tap() {
        let description = aggregate_description(&CFString::from_str("tap-uid"));
        let get = |k: &CStr| description.get(&CFString::from_str(&k.to_string_lossy()));
        let private = get(kAudioAggregateDeviceIsPrivateKey).unwrap();
        assert_eq!(
            private.downcast_ref::<CFNumber>().unwrap().as_i32(),
            Some(1)
        );
        let taps = get(kAudioAggregateDeviceTapListKey).unwrap();
        assert_eq!(taps.downcast_ref::<CFArray>().unwrap().count(), 1);
        assert_eq!(description.len(), 4);
    }

    #[test]
    fn the_callback_reads_interleaved_and_planar_buffers() {
        #[repr(C)]
        struct Planar {
            count: u32,
            buffers: [AudioBuffer; 2],
        }
        fn buffer(samples: &mut [f32], channels: u32) -> AudioBuffer {
            AudioBuffer {
                mNumberChannels: channels,
                mDataByteSize: size_of_val(samples) as u32,
                mData: samples.as_mut_ptr().cast(),
            }
        }
        let ring = Ring::new(16);
        let (mut left, mut right, mut both) = ([1., 3.], [2., 4.], [5., 6., 7., 8.]);
        for (count, buffers) in [
            (2, [buffer(&mut left, 1), buffer(&mut right, 1)]),
            (1, [buffer(&mut both, 2), buffer(&mut [], 0)]),
        ] {
            let mut list = Planar { count, buffers };
            let list = NonNull::from(&mut list).cast();
            let mut time: AudioTimeStamp = unsafe { std::mem::zeroed() };
            let time = NonNull::from(&mut time);
            let context = (&raw const ring).cast_mut().cast();
            unsafe { on_audio(0, time, list, time, list, time, context) };
        }
        let mut out = Vec::new();
        ring.drain(&mut out);
        assert_eq!(out, [1., 2., 3., 4., 5., 6., 7., 8.]);
    }
}
