use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CACHE_FILE: &str = "location.json";
pub const MAX_AGE_SECS: f64 = 86_400.;
pub const IP_SERVICES: [&str; 2] = [
    "https://ipwho.is/?fields=success,latitude,longitude",
    "https://ipapi.co/json/",
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
}

impl Point {
    #[must_use]
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        let valid = lat.is_finite()
            && lon.is_finite()
            && (-90. ..=90.).contains(&lat)
            && (-180. ..=180.).contains(&lon)
            && (lat != 0. || lon != 0.);
        valid.then(|| Self {
            lat: (lat * 100.).round() / 100.,
            lon: (lon * 100.).round() / 100.,
        })
    }

    #[must_use]
    pub fn query(&self) -> String {
        format!("?lat={:.2}&lon={:.2}", self.lat, self.lon)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cached {
    pub point: Point,
    pub at: f64,
    pub source: String,
}

impl Cached {
    #[must_use]
    pub fn fresh(&self, now: f64) -> bool {
        now >= self.at && now - self.at < MAX_AGE_SECS
    }
}

#[derive(Deserialize)]
struct IpBody {
    success: Option<bool>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[must_use]
pub fn parse_ip(body: &[u8]) -> Option<Point> {
    let b: IpBody = serde_json::from_slice(body).ok()?;
    if b.success == Some(false) {
        return None;
    }
    Point::new(b.latitude?, b.longitude?)
}

#[must_use]
pub fn cache_path() -> Option<PathBuf> {
    crate::config::default_path().and_then(|p| p.parent().map(|d| d.join(CACHE_FILE)))
}

#[must_use]
pub fn read_cache(path: &Path) -> Option<Cached> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_cache(path: &Path, cached: &Cached) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(bytes) = serde_json::to_vec(cached) {
        crate::lockscreen::atomic_write(path, &bytes).ok();
    }
}

fn from_ip() -> Option<Point> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(true)
        .build()
        .into();
    IP_SERVICES.iter().find_map(|url| {
        let body = agent
            .get(*url)
            .header("user-agent", "bulb-engine")
            .call()
            .ok()?
            .into_body()
            .with_config()
            .limit(64 * 1024)
            .read_to_vec()
            .ok()?;
        parse_ip(&body)
    })
}

#[must_use]
pub fn locate(now: f64) -> Option<Point> {
    let path = cache_path();
    if let Some(c) = path
        .as_deref()
        .and_then(read_cache)
        .filter(|c| c.fresh(now))
    {
        crate::logfile::info(&format!("weather location from cache ({})", c.source));
        return Some(c.point);
    }
    let (point, source) = match os::locate() {
        Some(p) => (p, os::NAME),
        None => (from_ip()?, "ip"),
    };
    crate::logfile::info(&format!("weather location from {source}"));
    if let Some(path) = path {
        write_cache(
            &path,
            &Cached {
                point,
                at: now,
                source: source.to_owned(),
            },
        );
    }
    Some(point)
}

#[cfg(windows)]
mod os {
    use super::Point;
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    use windows::Foundation::TimeSpan;

    pub const NAME: &str = "windows";

    pub fn locate() -> Option<Point> {
        let status = Geolocator::RequestAccessAsync().ok()?.join().ok()?;
        if status != GeolocationAccessStatus::Allowed {
            return None;
        }
        let locator = Geolocator::new().ok()?;
        let age = TimeSpan {
            Duration: 3_600 * 10_000_000,
        };
        let timeout = TimeSpan {
            Duration: 10 * 10_000_000,
        };
        let position = locator
            .GetGeopositionAsyncWithAgeAndTimeout(age, timeout)
            .ok()?
            .join()
            .ok()?
            .Coordinate()
            .ok()?
            .Point()
            .ok()?
            .Position()
            .ok()?;
        Point::new(position.Latitude, position.Longitude)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Point;
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    pub const NAME: &str = "corelocation";
    const AUTHORIZED_ALWAYS: i32 = 3;
    const AUTHORIZED_WHEN_IN_USE: i32 = 4;

    #[link(name = "CoreLocation", kind = "framework")]
    unsafe extern "C" {}

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coordinate {
        lat: f64,
        lon: f64,
    }

    unsafe impl Encode for Coordinate {
        const ENCODING: Encoding =
            Encoding::Struct("CLLocationCoordinate2D", &[f64::ENCODING, f64::ENCODING]);
    }

    fn last(manager: &AnyObject) -> Option<Point> {
        let location: Option<Retained<AnyObject>> = unsafe { msg_send![manager, location] };
        let c: Coordinate = unsafe { msg_send![&*location?, coordinate] };
        Point::new(c.lat, c.lon)
    }

    fn spin(seconds: f64) {
        let (Some(run_loop), Some(date)) = (AnyClass::get(c"NSRunLoop"), AnyClass::get(c"NSDate"))
        else {
            return;
        };
        unsafe {
            let current: Retained<AnyObject> = msg_send![run_loop, currentRunLoop];
            let until: Retained<AnyObject> = msg_send![date, dateWithTimeIntervalSinceNow: seconds];
            let _: () = msg_send![&*current, runUntilDate: &*until];
        }
    }

    pub fn locate() -> Option<Point> {
        let class = AnyClass::get(c"CLLocationManager")?;
        let enabled: Bool = unsafe { msg_send![class, locationServicesEnabled] };
        if !enabled.as_bool() {
            return None;
        }
        let manager: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let status: i32 = unsafe { msg_send![&*manager, authorizationStatus] };
        if status != AUTHORIZED_ALWAYS && status != AUTHORIZED_WHEN_IN_USE {
            return None;
        }
        if let Some(p) = last(&manager) {
            return Some(p);
        }
        unsafe {
            let _: () = msg_send![&*manager, startUpdatingLocation];
        }
        let found = (0..20).find_map(|_| {
            spin(0.25);
            last(&manager)
        });
        unsafe {
            let _: () = msg_send![&*manager, stopUpdatingLocation];
        }
        found
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    use super::Point;

    pub const NAME: &str = "os";

    pub const fn locate() -> Option<Point> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ip_services_and_rounds() {
        assert_eq!(
            parse_ip(br#"{"success":true,"latitude":44.8526,"longitude":65.5091}"#),
            Some(Point {
                lat: 44.85,
                lon: 65.51
            })
        );
        assert_eq!(
            parse_ip(br#"{"latitude":-33.868,"longitude":151.209,"city":"x"}"#),
            Some(Point {
                lat: -33.87,
                lon: 151.21
            })
        );
        assert_eq!(parse_ip(br#"{"success":false,"message":"limit"}"#), None);
        assert_eq!(parse_ip(br#"{"latitude":0,"longitude":0}"#), None);
        assert_eq!(parse_ip(br#"{"latitude":95,"longitude":10}"#), None);
        assert_eq!(parse_ip(b"nope"), None);
    }

    #[test]
    fn cache_lives_one_day() {
        let c = Cached {
            point: Point { lat: 1., lon: 2. },
            at: 1000.,
            source: "ip".into(),
        };
        assert!(c.fresh(1000.));
        assert!(c.fresh(1000. + MAX_AGE_SECS - 1.));
        assert!(!c.fresh(1000. + MAX_AGE_SECS));
        assert!(!c.fresh(999.));
        assert_eq!(c.point.query(), "?lat=1.00&lon=2.00");
    }
}
