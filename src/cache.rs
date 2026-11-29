//! Small on-disk caches in the platform cache directory:
//! - the last forecast for the six most recent places, so the app opens instantly,
//!   switching saved places is instant, and there's something to show offline;
//! - the condensed historical-climate table per place (refreshed monthly);
//! - when the last "rain starting soon" notification went out.

use std::path::PathBuf;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::services::{ClimateDay, Place};
use crate::weather::WeatherData;

const LAST_MAX: usize = 6;
const CLIMATE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

fn dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "arc360hub", "StormView").map(|d| d.cache_dir().to_path_buf())
}

fn read<T: DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(dir()?.join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write<T: Serialize>(name: &str, v: &T) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let p = d.join(name);
    let tmp = p.with_extension("tmp");
    if let Ok(bytes) = serde_json::to_vec(v) {
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/* ------------------------------------------------------- last forecasts */

#[derive(Serialize, Deserialize)]
struct LastEntry {
    key: String,
    data: WeatherData,
}

/// Forecasts are kept per place, provider and units.
pub fn weather_key(p: &Place, api: &str, units: &str) -> String {
    format!("{:.3},{:.3}|{api}|{units}", p.lat, p.lon)
}

pub fn last_weather(key: &str) -> Option<WeatherData> {
    read::<Vec<LastEntry>>("last-weather.json")?.into_iter().find(|e| e.key == key).map(|e| e.data)
}

pub fn save_weather(key: &str, data: &WeatherData) {
    let mut list: Vec<LastEntry> = read("last-weather.json").unwrap_or_default();
    list.retain(|e| e.key != key);
    list.insert(0, LastEntry { key: key.to_string(), data: data.clone() });
    list.truncate(LAST_MAX);
    write("last-weather.json", &list);
}

/* ------------------------------------------------------- climate */

#[derive(Serialize, Deserialize)]
struct ClimateFile {
    at: i64,
    days: Vec<ClimateDay>,
}

fn climate_name(lat: f64, lon: f64) -> String {
    format!("climate-{lat:.2},{lon:.2}.json")
}

/// The cached table for a place, if it's less than a month old.
pub fn climate(lat: f64, lon: f64) -> Option<Vec<ClimateDay>> {
    read::<ClimateFile>(&climate_name(lat, lon)).filter(|f| now_ms() - f.at < CLIMATE_TTL_MS && f.days.len() == 366).map(|f| f.days)
}

pub fn save_climate(lat: f64, lon: f64, days: &[ClimateDay]) {
    write(&climate_name(lat, lon), &ClimateFile { at: now_ms(), days: days.to_vec() });
}

/* ------------------------------------------------------- radar frames */

// The last radar frame list, so the map can start loading the newest known frame
// right away instead of waiting for the list. LibreWXR keeps past frames for about
// two hours; only past frames still comfortably inside that are reused.
#[derive(Serialize, Deserialize)]
struct FrameEntry {
    time: i64,
    path: String,
}

pub fn save_frames(frames: &[crate::services::RadarFrame]) {
    let past: Vec<FrameEntry> = frames.iter().filter(|f| f.kind == "past").map(|f| FrameEntry { time: f.time, path: f.path.clone() }).collect();
    write("radar-frames.json", &past);
}

pub fn frames() -> Option<Vec<crate::services::RadarFrame>> {
    let cutoff = now_ms() / 1000 - 100 * 60;
    let list: Vec<crate::services::RadarFrame> = read::<Vec<FrameEntry>>("radar-frames.json")?
        .into_iter()
        .filter(|f| f.time >= cutoff)
        .map(|f| crate::services::RadarFrame { time: f.time, path: f.path, host: crate::services::LIBREWXR_HOST, kind: "past" })
        .collect();
    (!list.is_empty()).then_some(list)
}

/* ------------------------------------------------------- rain notice */

pub fn last_rain_notice() -> i64 {
    read("rain-notice.json").unwrap_or(0)
}

pub fn set_rain_notice(at: i64) {
    write("rain-notice.json", &at);
}
