use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::tools::BoxFuture;

pub const WEATHER_TTL: Duration = Duration::from_secs(10 * 60);
pub const PLACE_TTL: Duration = Duration::from_secs(24 * 3600);
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CITY_CHARS: usize = 64;
const TREND_HOURS: usize = 6;
const FORECAST_DAYS: usize = 3;
const MAX_BODY: usize = 256 << 10;

const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
const GEOCODE_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";
const IP_LOCATE_URL: &str = "https://ipwho.is/?fields=success,city,latitude,longitude";

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Auto,
    City(String),
    Point(f64, f64),
}

impl Place {
    pub fn from_query(
        city: Option<&str>,
        lat: Option<f64>,
        lon: Option<f64>,
    ) -> Result<Self, String> {
        match (lat, lon) {
            (Some(lat), Some(lon)) => {
                if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                    return Err("lat/lon out of range".to_owned());
                }
                return Ok(Self::Point(coarse(lat), coarse(lon)));
            }
            (None, None) => {}
            _ => return Err("lat and lon go together".to_owned()),
        }
        let city = city.map(str::trim).unwrap_or_default();
        if city.is_empty() {
            return Ok(Self::Auto);
        }
        if city.chars().count() > MAX_CITY_CHARS || city.chars().any(char::is_control) {
            return Err("city is too long or has control characters".to_owned());
        }
        Ok(Self::City(city.to_owned()))
    }

    fn key(&self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::City(city) => format!("city:{}", city.to_lowercase()),
            Self::Point(lat, lon) => format!("point:{lat:.2},{lon:.2}"),
        }
    }
}

fn coarse(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Weather {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub place: String,
    pub temp: f64,
    pub feels: f64,
    pub condition: &'static str,
    pub day: bool,
    pub next: Vec<Hour>,
    pub days: Vec<Day>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hour {
    pub hour: u8,
    pub time: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    pub temp: f64,
    pub condition: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Day {
    pub date: String,
    pub min: f64,
    pub max: f64,
    pub condition: &'static str,
}

pub trait WeatherApi: Send + Sync {
    fn get<'a>(&'a self, url: String) -> BoxFuture<'a, Result<Vec<u8>, String>>;
}

pub struct HttpWeather {
    http: reqwest::Client,
}

impl HttpWeather {
    pub fn new() -> Result<Self, String> {
        let http = home_tls::public_https_client()
            .map_err(|error| format!("weather TLS roots: {error}"))?
            .timeout(FETCH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("home-hud/1")
            .build()
            .map_err(|error| format!("weather client: {error}"))?;
        Ok(Self { http })
    }
}

impl WeatherApi for HttpWeather {
    fn get<'a>(&'a self, url: String) -> BoxFuture<'a, Result<Vec<u8>, String>> {
        Box::pin(async move {
            let response = self
                .http
                .get(&url)
                .send()
                .await
                .map_err(|error| format!("weather request: {}", error.without_url()))?;
            if !response.status().is_success() {
                return Err(format!("weather status {}", response.status().as_u16()));
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|error| format!("weather body: {}", error.without_url()))?;
            if bytes.len() > MAX_BODY {
                return Err("weather body too large".to_owned());
            }
            Ok(bytes.to_vec())
        })
    }
}

type Slot<T> = Mutex<HashMap<String, (Instant, T)>>;

pub struct Forecasts {
    api: Arc<dyn WeatherApi>,
    places: Slot<Located>,
    weather: Slot<Weather>,
    ttl: Duration,
}

impl Forecasts {
    #[must_use]
    pub fn new(api: Arc<dyn WeatherApi>) -> Self {
        Self::with_ttl(api, WEATHER_TTL)
    }

    #[must_use]
    pub fn with_ttl(api: Arc<dyn WeatherApi>, ttl: Duration) -> Self {
        Self {
            api,
            places: Mutex::default(),
            weather: Mutex::default(),
            ttl,
        }
    }

    pub async fn weather(&self, place: &Place) -> Option<Weather> {
        let key = place.key();
        let mut cache = self.weather.lock().await;
        if let Some((at, weather)) = cache.get(&key)
            && at.elapsed() < self.ttl
        {
            return Some(weather.clone());
        }
        match self.fetch(place).await {
            Ok(weather) => {
                cache.insert(key, (Instant::now(), weather.clone()));
                Some(weather)
            }
            Err(error) => {
                tracing::warn!(%error, "hud weather failed");
                cache.get(&key).map(|(_, weather)| weather.clone())
            }
        }
    }

    async fn fetch(&self, place: &Place) -> Result<Weather, String> {
        let located = self.locate(place).await?;
        let url = forecast_url(located.lat, located.lon);
        let body = self.api.get(url).await?;
        let mut weather = parse_forecast(&body)?;
        weather.place = located.name;
        Ok(weather)
    }

    async fn locate(&self, place: &Place) -> Result<Located, String> {
        if let Place::Point(lat, lon) = place {
            return Ok(Located {
                name: String::new(),
                lat: *lat,
                lon: *lon,
            });
        }
        let key = place.key();
        let mut cache = self.places.lock().await;
        if let Some((at, located)) = cache.get(&key)
            && at.elapsed() < PLACE_TTL
        {
            return Ok(located.clone());
        }
        let located = match place {
            Place::City(city) => parse_geocode(&self.api.get(geocode_url(city)).await?)?,
            _ => parse_ip_locate(&self.api.get(IP_LOCATE_URL.to_owned()).await?)?,
        };
        cache.insert(key, (Instant::now(), located.clone()));
        drop(cache);
        Ok(located)
    }
}

#[must_use]
pub fn forecast_url(lat: f64, lon: f64) -> String {
    format!(
        "{FORECAST_URL}?latitude={lat:.2}&longitude={lon:.2}&current=temperature_2m,apparent_temperature,weather_code,is_day&hourly=temperature_2m,weather_code&forecast_hours={}&daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days={FORECAST_DAYS}&timezone=auto",
        TREND_HOURS + 1
    )
}

#[must_use]
pub fn geocode_url(city: &str) -> String {
    let encoded: String = city
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("{GEOCODE_URL}?name={encoded}&count=1&language=ru&format=json")
}

#[derive(Deserialize)]
struct ForecastBody {
    current: Current,
    #[serde(default)]
    utc_offset_seconds: Option<i32>,
    #[serde(default)]
    hourly: Option<Hourly>,
    #[serde(default)]
    daily: Option<Daily>,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    weather_code: Vec<Option<u16>>,
    temperature_2m_max: Vec<Option<f64>>,
    temperature_2m_min: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct Current {
    time: String,
    temperature_2m: f64,
    apparent_temperature: f64,
    weather_code: u16,
    #[serde(default = "day_default")]
    is_day: u8,
}

fn day_default() -> u8 {
    1
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    weather_code: Vec<Option<u16>>,
}

pub fn parse_forecast(body: &[u8]) -> Result<Weather, String> {
    let body: ForecastBody =
        serde_json::from_slice(body).map_err(|error| format!("forecast json: {error}"))?;
    let now_hour = hour_of(&body.current.time);
    let offset = body.utc_offset_seconds;
    let next = body
        .hourly
        .map(|hourly| {
            hourly
                .time
                .iter()
                .zip(hourly.temperature_2m)
                .zip(hourly.weather_code)
                .filter_map(|((time, temp), code)| {
                    let hour = hour_of(time)?;
                    Some(Hour {
                        hour,
                        time: format!("{hour:02}:00"),
                        at: offset.and_then(|seconds| unix_at(time, seconds)),
                        temp: temp?.round(),
                        condition: condition(code?),
                    })
                })
                .skip_while(|hour| Some(hour.hour) == now_hour)
                .take(TREND_HOURS)
                .collect()
        })
        .unwrap_or_default();
    let days = body
        .daily
        .map(|daily| {
            daily
                .time
                .into_iter()
                .zip(daily.weather_code)
                .zip(
                    daily
                        .temperature_2m_min
                        .into_iter()
                        .zip(daily.temperature_2m_max),
                )
                .filter_map(|((date, code), (min, max))| {
                    Some(Day {
                        date,
                        min: min?.round(),
                        max: max?.round(),
                        condition: condition(code?),
                    })
                })
                .take(FORECAST_DAYS)
                .collect()
        })
        .unwrap_or_default();
    Ok(Weather {
        place: String::new(),
        temp: body.current.temperature_2m.round(),
        feels: body.current.apparent_temperature.round(),
        condition: condition(body.current.weather_code),
        day: body.current.is_day == 1,
        next,
        days,
    })
}

pub fn unix_at(local: &str, offset_seconds: i32) -> Option<i64> {
    let civil: jiff::civil::DateTime = local.parse().ok()?;
    let offset = jiff::tz::Offset::from_seconds(offset_seconds).ok()?;
    Some(offset.to_timestamp(civil).ok()?.as_second())
}

fn hour_of(time: &str) -> Option<u8> {
    time.split_once('T')?.1.get(..2)?.parse().ok()
}

#[must_use]
pub fn condition(code: u16) -> &'static str {
    match code {
        0 => "clear",
        1 | 2 => "partly",
        45 | 48 => "fog",
        51..=57 => "drizzle",
        61..=67 | 80..=82 => "rain",
        71..=77 | 85 | 86 => "snow",
        95..=99 => "storm",
        _ => "cloudy",
    }
}

#[derive(Deserialize)]
struct GeocodeBody {
    #[serde(default)]
    results: Vec<GeocodeHit>,
}

#[derive(Deserialize)]
struct GeocodeHit {
    name: String,
    latitude: f64,
    longitude: f64,
}

pub fn parse_geocode(body: &[u8]) -> Result<Located, String> {
    let body: GeocodeBody =
        serde_json::from_slice(body).map_err(|error| format!("geocode json: {error}"))?;
    let hit = body
        .results
        .into_iter()
        .next()
        .ok_or_else(|| "city not found".to_owned())?;
    Ok(Located {
        name: hit.name,
        lat: hit.latitude,
        lon: hit.longitude,
    })
}

#[derive(Deserialize)]
struct IpBody {
    success: bool,
    #[serde(default)]
    city: String,
    #[serde(default)]
    latitude: f64,
    #[serde(default)]
    longitude: f64,
}

pub fn parse_ip_locate(body: &[u8]) -> Result<Located, String> {
    let body: IpBody =
        serde_json::from_slice(body).map_err(|error| format!("ip locate json: {error}"))?;
    if !body.success {
        return Err("ip locate refused".to_owned());
    }
    Ok(Located {
        name: body.city,
        lat: body.latitude,
        lon: body.longitude,
    })
}
