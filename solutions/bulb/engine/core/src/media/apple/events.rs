use super::{
    CHECK, Desk, Event, NOT_AUTHORIZED, PLAYERS, Player, Read, Track, Tracker, UserInfo,
    notified_track, scripted_playback,
};
use crate::media::{Playback, Shared};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSArray, NSError, NSString};
use std::ffi::c_void;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Instant;

const DELIVER_IMMEDIATELY: isize = 4;
const REPLY_TIMEOUT_SECS: f64 = 2.;
const WAIT_FOR_REPLY: usize = 0x3;
const NEVER_INTERACT: usize = 0x10;
const DONT_RECORD: usize = 0x1000;
const AUTO_RETURN_ID: i16 = -1;
const ANY_TRANSACTION: i32 = 0;

const CORE_SUITE: u32 = code(b"core");
const GET_DATA: u32 = code(b"getd");
const DIRECT_OBJECT: u32 = code(b"----");
const ERROR_NUMBER: u32 = code(b"errn");
const OBJECT_SPECIFIER: u32 = code(b"obj ");
const DESIRED_CLASS: u32 = code(b"want");
const CONTAINER: u32 = code(b"from");
const KEY_FORM: u32 = code(b"form");
const KEY_DATA: u32 = code(b"seld");
const PROPERTY: u32 = code(b"prop");

const PLAYER_STATE: u32 = code(b"pPlS");
const PLAYER_POSITION: u32 = code(b"pPos");
const CURRENT_TRACK: u32 = code(b"pTrk");
const NAME: u32 = code(b"pnam");
const ARTIST: u32 = code(b"pArt");
const ALBUM: u32 = code(b"pAlb");
const DURATION: u32 = code(b"pDur");

type Callback =
    unsafe extern "C" fn(*const c_void, *const c_void, *const c_void, *const c_void, *const c_void);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFNotificationCenterGetDistributedCenter() -> *const c_void;
    fn CFNotificationCenterAddObserver(
        center: *const c_void,
        observer: *const c_void,
        callback: Callback,
        name: *const c_void,
        object: *const c_void,
        suspension: isize,
    );
}

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

struct Dictionary<'a>(&'a AnyObject);

impl Dictionary<'_> {
    fn get(&self, key: &str, class: &AnyClass) -> Option<Retained<AnyObject>> {
        let key = NSString::from_str(key);
        unsafe {
            let value: Option<Retained<AnyObject>> = msg_send![self.0, objectForKey: &*key];
            value.filter(|v| {
                let matches: Bool = msg_send![&**v, isKindOfClass: class];
                matches.as_bool()
            })
        }
    }
}

impl UserInfo for Dictionary<'_> {
    fn text(&self, key: &str) -> Option<String> {
        let value = self.get(key, class!(NSString))?;
        value.downcast::<NSString>().ok().map(|s| s.to_string())
    }

    fn number(&self, key: &str) -> Option<f64> {
        let value = self.get(key, class!(NSNumber))?;
        Some(unsafe { msg_send![&*value, doubleValue] })
    }
}

struct Observer {
    index: usize,
    player: Player,
    events: Sender<Event>,
}

unsafe extern "C" fn notified(
    _: *const c_void,
    observer: *const c_void,
    _: *const c_void,
    _: *const c_void,
    info: *const c_void,
) {
    let at = Instant::now();
    autoreleasepool(|_| {
        let (Some(observer), Some(info)) = (unsafe {
            (
                observer.cast::<Observer>().as_ref(),
                info.cast::<AnyObject>().as_ref(),
            )
        }) else {
            return;
        };
        observer
            .events
            .send(Event {
                player: observer.index,
                at,
                track: notified_track(&observer.player, &Dictionary(info)),
            })
            .ok();
    });
}

fn observe(index: usize, player: Player, events: Sender<Event>) {
    let name = NSString::from_str(player.notification);
    let observer = Box::leak(Box::new(Observer {
        index,
        player,
        events,
    }));
    unsafe {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDistributedCenter(),
            std::ptr::from_ref(observer).cast(),
            notified,
            Retained::as_ptr(&name).cast(),
            std::ptr::null(),
            DELIVER_IMMEDIATELY,
        );
    }
}

fn read_error(number: isize) -> Read {
    if number == NOT_AUTHORIZED {
        Read::Denied
    } else {
        Read::Failed
    }
}

type Descriptor = Retained<AnyObject>;

fn property(property: u32, container: &AnyObject) -> Option<Descriptor> {
    let class = class!(NSAppleEventDescriptor);
    unsafe {
        let record: Descriptor = msg_send![class, recordDescriptor];
        let want: Descriptor = msg_send![class, descriptorWithTypeCode: PROPERTY];
        let form: Descriptor = msg_send![class, descriptorWithEnumCode: PROPERTY];
        let data: Descriptor = msg_send![class, descriptorWithTypeCode: property];
        let _: () = msg_send![&*record, setDescriptor: &*want, forKeyword: DESIRED_CLASS];
        let _: () = msg_send![&*record, setDescriptor: &*form, forKeyword: KEY_FORM];
        let _: () = msg_send![&*record, setDescriptor: &*data, forKeyword: KEY_DATA];
        let _: () = msg_send![&*record, setDescriptor: container, forKeyword: CONTAINER];
        msg_send![&*record, coerceToDescriptorType: OBJECT_SPECIFIER]
    }
}

fn ask(pid: i32, object: &AnyObject) -> Result<Descriptor, Read> {
    let class = class!(NSAppleEventDescriptor);
    unsafe {
        let target: Descriptor = msg_send![class, descriptorWithProcessIdentifier: pid];
        let event: Descriptor = msg_send![
            class,
            appleEventWithEventClass: CORE_SUITE,
            eventID: GET_DATA,
            targetDescriptor: &*target,
            returnID: AUTO_RETURN_ID,
            transactionID: ANY_TRANSACTION
        ];
        let _: () = msg_send![&*event, setParamDescriptor: object, forKeyword: DIRECT_OBJECT];
        let reply: Result<Descriptor, Retained<NSError>> = msg_send![
            &*event,
            sendEventWithOptions: WAIT_FOR_REPLY | NEVER_INTERACT | DONT_RECORD,
            timeout: REPLY_TIMEOUT_SECS,
            error: _
        ];
        let reply = reply.map_err(|e| read_error(e.code()))?;
        let error: Option<Descriptor> = msg_send![&*reply, paramDescriptorForKeyword: ERROR_NUMBER];
        if let Some(error) = error {
            let number: i32 = msg_send![&*error, int32Value];
            if number != 0 {
                return Err(read_error(number as isize));
            }
        }
        let value: Option<Descriptor> =
            msg_send![&*reply, paramDescriptorForKeyword: DIRECT_OBJECT];
        value.ok_or(Read::Failed)
    }
}

fn text(value: &AnyObject) -> String {
    let text: Option<Retained<NSString>> = unsafe { msg_send![value, stringValue] };
    text.map(|t| t.to_string()).unwrap_or_default()
}

fn number(value: &AnyObject) -> f64 {
    unsafe { msg_send![value, doubleValue] }
}

fn read_track(player: &Player, pid: i32) -> Result<Track, Read> {
    let application: Descriptor =
        unsafe { msg_send![class!(NSAppleEventDescriptor), nullDescriptor] };
    let get = |code, container: &AnyObject| {
        property(code, container)
            .ok_or(Read::Failed)
            .and_then(|object| ask(pid, &object))
    };
    let state = get(PLAYER_STATE, &application)?;
    let state: u32 = unsafe { msg_send![&*state, enumCodeValue] };
    let playback = scripted_playback(&state.to_be_bytes());
    if playback == Playback::Stopped {
        return Ok(Track {
            playback,
            ..Track::default()
        });
    }
    let current = property(CURRENT_TRACK, &application).ok_or(Read::Failed)?;
    Ok(Track {
        playback,
        title: text(&*get(NAME, &current)?),
        artist: text(&*get(ARTIST, &current)?),
        album: text(&*get(ALBUM, &current)?),
        duration: get(DURATION, &current)
            .ok()
            .map(|d| number(&d) / f64::from(player.duration_unit)),
        position: get(PLAYER_POSITION, &application).ok().map(|p| number(&p)),
    })
}

struct Workspace;

impl Desk for Workspace {
    type App = i32;

    fn running(&self, player: &Player) -> Option<i32> {
        autoreleasepool(|_| {
            let bundle = NSString::from_str(player.bundle);
            unsafe {
                let apps: Retained<NSArray> = msg_send![
                    class!(NSRunningApplication),
                    runningApplicationsWithBundleIdentifier: &*bundle
                ];
                let app: Option<Retained<AnyObject>> = msg_send![&*apps, firstObject];
                let pid: i32 = msg_send![&*app?, processIdentifier];
                (pid > 0).then_some(pid)
            }
        })
    }

    fn read(&self, player: &Player, pid: &i32) -> Read {
        autoreleasepool(|_| read_track(player, *pid).map_or_else(|e| e, Read::Track))
    }
}

pub fn spawn(shared: Shared) {
    let (sender, events) = channel();
    for (index, player) in PLAYERS.into_iter().enumerate() {
        observe(index, player, sender.clone());
    }
    std::thread::Builder::new()
        .name("bulb-apple-media".into())
        .spawn(move || {
            let mut tracker = Tracker::default();
            loop {
                if shared.wait_until_drawn() {
                    tracker.reconcile_now();
                }
                for event in events.try_iter() {
                    tracker.event(&event);
                }
                shared.set(tracker.step(&Workspace, Instant::now));
                match events.recv_timeout(CHECK) {
                    Ok(event) => tracker.event(&event),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_that_is_not_installed_is_not_running() {
        assert_eq!(
            Workspace.running(&Player {
                bundle: "home.bulb.no-such-player",
                ..PLAYERS[0]
            }),
            None
        );
    }

    #[test]
    #[ignore = "needs a desktop session"]
    fn the_finder_is_running() {
        let finder = Player {
            bundle: "com.apple.finder",
            ..PLAYERS[0]
        };
        assert!(Workspace.running(&finder).is_some());
    }

    #[test]
    fn a_foundation_dictionary_is_read_by_type() {
        unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
            let number: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithDouble: 12.5_f64];
            for (key, value) in [("Name", "Song"), ("Player State", "Playing")] {
                let _: () = msg_send![
                    &*info,
                    setObject: &*NSString::from_str(value),
                    forKey: &*NSString::from_str(key)
                ];
            }
            for key in ["Artist", "Playback Position"] {
                let _: () =
                    msg_send![&*info, setObject: &*number, forKey: &*NSString::from_str(key)];
            }
            let track = notified_track(&PLAYERS[0], &Dictionary(&info));
            assert_eq!(track.playback, Playback::Playing);
            assert_eq!(track.title, "Song");
            assert_eq!(track.artist, "");
            assert_eq!(track.position, Some(12.5));
            assert_eq!(track.duration, None);
        }
    }

    #[test]
    #[ignore = "needs a running player and Automation access for the terminal"]
    fn running_players_answer() {
        for player in &PLAYERS {
            if let Some(pid) = Workspace.running(player) {
                let started = Instant::now();
                let read = Workspace.read(player, &pid);
                eprintln!("{} {read:?} in {:?}", player.name, started.elapsed());
                assert!(matches!(read, Read::Track(_)));
            }
        }
    }
}
