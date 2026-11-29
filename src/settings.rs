//! Persisted user settings — every option from the web app's settings panel,
//! plus Material You theming. Stored as JSON in the platform config directory.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::services::Place;

pub const WIDGET_IDS: [(&str, &str); 19] = [
    ("alerts", "Weather Alerts"),
    ("rainNow", "Rain in the Next Hour"),
    ("hourly", "Hourly Forecast"),
    ("tempGraph", "Temperature Graph"),
    ("daily", "Daily Forecast"),
    ("sunrise", "Sunrise & Sunset"),
    ("details", "Weather Details"),
    ("aqi", "Air Quality"),
    ("windCompass", "Wind Compass"),
    ("feelsLike", "Feels Like"),
    ("precipOutlook", "Precipitation Outlook"),
    ("daylight", "Daylight"),
    ("uvIndex", "UV Index"),
    ("moonPhase", "Moon Phase"),
    ("outlook", "Today's Outlook"),
    ("futureWeather", "Future Weather"),
    ("monthOutlook", "Month Outlook"),
    ("windGusts", "Wind & Gusts"),
    ("climate", "Historical Climate"),
];

/// Icon + one-line description for each widget, shown in the Add widgets sheet.
pub fn widget_info(id: &str) -> (&'static str, &'static str) {
    match id {
        "alerts" => ("warning", "Active NWS warnings and advisories for your location."),
        "hourly" => ("schedule", "The next 24 hours at a glance. Click an hour for details."),
        "daily" => ("calendar_month", "Highs, lows and rain chances for the week."),
        "sunrise" => ("wb_twilight", "Today's sunrise and sunset times."),
        "details" => ("info", "Humidity, wind, pressure, visibility, UV and more."),
        "aqi" => ("air", "US air quality index with a pollutant breakdown."),
        "windCompass" => ("explore", "Wind speed and direction on a compass."),
        "feelsLike" => ("thermostat", "How the temperature actually feels, and why."),
        "precipOutlook" => ("umbrella", "Rain chances for the next 8 hours."),
        "daylight" => ("clear_day", "Hours of daylight and the sun's progress today."),
        "uvIndex" => ("sunny", "Current UV level with sun protection advice."),
        "moonPhase" => ("dark_mode", "Tonight's moon phase and illumination."),
        "outlook" => ("tips_and_updates", "Quick tips: umbrella, sunscreen, bundle up."),
        "futureWeather" => ("event_upcoming", "A long-range outlook for any date up to 7 months out."),
        "monthOutlook" => ("date_range", "A day-by-day outlook for a whole month."),
        "rainNow" => ("rainy", "When rain starts and stops over the next two hours, in 15-minute steps."),
        "tempGraph" => ("show_chart", "Temperature and feels-like for the next 24 hours, with rain chances."),
        "windGusts" => ("wind_power", "Wind speed, gusts and direction hour by hour."),
        "climate" => ("history", "Today's normal high and low, and the record extremes since 1991."),
        _ => ("widgets", ""),
    }
}

pub fn widget_label(id: &str) -> &'static str {
    WIDGET_IDS.iter().find(|x| x.0 == id).map(|x| x.1).unwrap_or("")
}

pub const DETAIL_FIELDS: [(&str, &str); 9] = [
    ("humidity", "Humidity"),
    ("wind", "Wind"),
    ("visibility", "Visibility"),
    ("pressure", "Pressure"),
    ("dewPoint", "Dew Point"),
    ("uvIndex", "UV Index"),
    ("cloudCover", "Cloud Cover"),
    ("precip", "Precipitation"),
    ("aqi", "Air Quality"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WidgetPref {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    // Material You
    pub theme_mode: String,      // system | light | dark
    pub color_source: String,    // preset id | adaptive | custom
    pub custom_seed: String,     // #rrggbb
    pub scheme_variant: String,  // tonal-spot | expressive | vibrant | ...
    pub contrast: String,        // standard | medium | high
    pub map_style: String,       // material | streets
    pub press_style: String,     // morph | ripple | both
    pub weather_scene: bool,     // animated scene behind the hero
    pub scene_season: String,    // auto | off | spring | summer | fall | winter
    // Layout
    pub sidebar_position: String, // left | right
    /// Old on/off "Compact layout" switch, read only to migrate to `layout_mode`.
    #[serde(skip_serializing)]
    pub compact_layout: Option<bool>,
    pub layout_mode: String,      // auto | desktop | mobile
    pub sidebar_collapsed: bool,  // desktop layout: sidebar tucked away for a full-width map
    pub custom_frame: bool, // Material title bar instead of the OS window frame
    // Widgets
    pub widgets: Vec<WidgetPref>,
    pub details_fields: Vec<String>, // hidden detail fields
    pub aqi_show_pollutants: bool,
    // Weather
    pub weather_api: String, // openmeteo | nws
    pub units: String,       // imperial | metric
    pub location: Option<Place>,
    pub saved_locations: Vec<Place>,
    // Radar (LibreWXR)
    pub map_layer: String, // radar | aqi
    pub radar_opacity: f32,
    pub radar_tile_quality: u32,
    pub radar_rendering: String, // device | server
    pub radar_color_scheme: u32,
    pub radar_frame_fade: bool,
    pub radar_smooth: bool,
    pub radar_snow: bool,
    pub show_nowcast: bool,
    pub show_satellite: bool,
    pub show_alert_polygons: bool,
    pub show_advisories: bool,
    pub show_arrows: bool,
    pub show_lightning: bool, // live strikes from Blitzortung.org
    pub map_zoom: f64,
    // Notifications
    pub notifications_enabled: bool,
    pub notif_nws: bool,
    pub notif_aqi: bool,
    pub notif_rain: bool, // "rain starting soon" from the 15-minute nowcast
    // Assistant
    pub assistant_provider: String, // ollama | openai
    pub assistant_base_url: String,
    pub assistant_model: String,
    // Misc
    pub dismissed_whats_new: String,
}

impl Default for Settings {
    fn default() -> Self {
        let default_on = ["alerts", "rainNow", "hourly", "tempGraph", "daily", "sunrise", "details"];
        Settings {
            theme_mode: "system".into(),
            color_source: "storm".into(),
            custom_seed: "#4f8ef5".into(),
            scheme_variant: "tonal-spot".into(),
            contrast: "standard".into(),
            map_style: "material".into(),
            press_style: "morph".into(),
            weather_scene: true,
            scene_season: "auto".into(),
            sidebar_position: "left".into(),
            compact_layout: None,
            layout_mode: "auto".into(),
            sidebar_collapsed: false,
            custom_frame: true,
            widgets: WIDGET_IDS
                .iter()
                .map(|(id, _)| WidgetPref { id: id.to_string(), enabled: default_on.contains(id) })
                .collect(),
            details_fields: vec![],
            aqi_show_pollutants: true,
            weather_api: "openmeteo".into(),
            units: "imperial".into(),
            location: None,
            saved_locations: vec![],
            map_layer: "radar".into(),
            radar_opacity: 0.75,
            radar_tile_quality: 512,
            radar_rendering: "device".into(),
            radar_color_scheme: 7,
            radar_frame_fade: false,
            radar_smooth: true,
            radar_snow: true,
            show_nowcast: true,
            show_satellite: false,
            show_alert_polygons: true,
            show_advisories: false,
            show_arrows: false,
            show_lightning: false,
            map_zoom: 7.0,
            notifications_enabled: false,
            notif_nws: true,
            notif_aqi: true,
            notif_rain: true,
            assistant_provider: "ollama".into(),
            assistant_base_url: "http://localhost:11434".into(),
            assistant_model: String::new(),
            dismissed_whats_new: String::new(),
        }
    }
}

fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "arc360hub", "StormView").map(|d| d.config_dir().join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // The old "Compact layout" switch: off meant always use the desktop layout.
        if s.compact_layout.take() == Some(false) {
            s.layout_mode = "desktop".into();
        }
        // Keep saved order/enabled state, drop unknown ids, append widgets added since
        // switched off, so an existing home screen never changes by itself.
        s.widgets.retain(|w| WIDGET_IDS.iter().any(|(id, _)| *id == w.id));
        for (id, _) in WIDGET_IDS {
            if !s.widgets.iter().any(|w| w.id == id) {
                s.widgets.push(WidgetPref { id: id.into(), enabled: false });
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    pub fn widget_enabled(&self, id: &str) -> bool {
        self.widgets.iter().any(|w| w.id == id && w.enabled)
    }

    pub fn detail_visible(&self, key: &str) -> bool {
        !self.details_fields.iter().any(|k| k == key)
    }

    pub fn metric(&self) -> bool {
        self.units == "metric"
    }
}
