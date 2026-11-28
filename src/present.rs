//! Turns weather data into display-ready values for the Slint `Weather` global —
//! the logic of every web-app widget (UV/AQI scales, feels-like explanations,
//! today's outlook tips, moon phase…) lives here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use chrono::{DateTime, Local, TimeZone, Timelike};
use material_colors::color::Rgb;
use slint::{Image, ModelRc, SharedString, VecModel};

use crate::settings::Settings;
use crate::theme::{semantic, Semantic as Sem};
use crate::weather::{Alert, Day, Hour, WeatherData};
use crate::services::{ClimateDay, Nowcast};
use crate::{AlertItem, Bar, Chart, ChartLine, ChartPoint, ChartTick, DayItem, HourItem, InfoTile, KeyValue, MiniHour, RainBar, Tint, Tip};

mod icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

thread_local! {
    static ICONS: RefCell<HashMap<(String, u32), Image>> = RefCell::new(HashMap::new());
}

/// Name of a Material Symbols icon (`foo` outlined, `foo-fill` filled) for the UI.
pub fn icon(name: &str) -> SharedString {
    name.into()
}

/// The icon's alpha mask filled with `color`. Tinting here instead of with Slint's
/// `colorize` avoids a renderer path that reads uninitialized GPU memory on some
/// drivers (it showed bits of other icons inside icons). Cached per name + color.
pub fn tinted(name: &str, color: slint::Color) -> Image {
    let key = (name.to_string(), color.as_argb_encoded());
    ICONS.with(|c| {
        c.borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let Some(img) = icons::icon_bytes(name)
                    .or_else(|| icons::icon_bytes(name.trim_end_matches("-fill")))
                    .and_then(|b| image::load_from_memory(b).ok())
                else {
                    return Image::default();
                };
                let mut rgba = img.to_rgba8();
                let (r, g, b, a) = (color.red(), color.green(), color.blue(), color.alpha() as u32);
                for px in rgba.pixels_mut() {
                    px.0 = [r, g, b, ((px.0[3] as u32 * a) / 255) as u8];
                }
                let (w, h) = rgba.dimensions();
                Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(rgba.as_raw(), w, h))
            })
            .clone()
    })
}

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

pub fn tint(s: Sem) -> Tint {
    Tint { color: s.color, container: s.container, on_container: s.on_container }
}

/* ------------------------------------------------------------- visuals */

pub struct Visual {
    pub icon: &'static str,
    pub shape: &'static str,
    pub hue: u32,
    pub label: &'static str,
}

pub fn visual(code: i64, is_day: bool) -> Visual {
    let label = crate::weather::wmo_description(code);
    let v = |icon, shape, hue| Visual { icon, shape, hue, label };
    match code {
        0 | 1 if is_day => v("clear_day", "sunny", 0xf2b705),
        0 | 1 => v("bedtime", "12-sided-cookie", 0x8d8cff),
        2 if is_day => v("partly_cloudy_day", "puffy", 0xe9a93a),
        2 => v("partly_cloudy_night", "puffy", 0x8d8cff),
        3 => v("cloud", "puffy", 0x7d8ba3),
        45 | 48 => v("foggy", "4-sided-cookie", 0x8a94a6),
        56 | 57 | 66 | 67 => v("weather_mix", "7-sided-cookie", 0x5fb4e8),
        51..=55 => v("rainy_light", "6-sided-cookie", 0x4f8ef5),
        65 | 82 => v("rainy_heavy", "7-sided-cookie", 0x2f6fe0),
        61..=63 | 80 | 81 => v("rainy", "7-sided-cookie", 0x3d7ff0),
        77 => v("grain", "flower", 0x7cc6e8),
        75 | 86 => v("snowing_heavy", "flower", 0x6fc0e8),
        71..=86 => v("weather_snowy", "flower", 0x7cc6e8),
        96 | 99 => v("weather_hail", "burst", 0xa463e8),
        95 => v("thunderstorm", "soft-burst", 0x8f5ee8),
        _ => v("cloud", "puffy", 0x7d8ba3),
    }
}

pub fn uv_info(uv: f64) -> (&'static str, u32, &'static str) {
    if uv <= 2.0 {
        ("Low", 0x3fbf5f, "Minimal protection needed for most people.")
    } else if uv <= 5.0 {
        ("Moderate", 0xe8c22a, "Wear sunglasses and use sunscreen on bright days.")
    } else if uv <= 7.0 {
        ("High", 0xf08a2c, "Wear sunscreen and a hat — seek shade around midday.")
    } else if uv <= 10.0 {
        ("Very High", 0xe5484d, "Unprotected skin can burn quickly — take extra precautions.")
    } else {
        ("Extreme", 0xc050e0, "Avoid sun exposure during midday hours if possible.")
    }
}

pub const AQI_SCALE: [(f64, u32, &str, &str); 6] = [
    (50.0, 0x00c853, "Good", "Air quality is satisfactory and poses little or no risk."),
    (100.0, 0xe8c200, "Moderate", "Acceptable quality. Unusually sensitive individuals may experience minor effects."),
    (150.0, 0xff7e00, "Unhealthy for Sensitive Groups", "Sensitive groups may experience health effects. The general public is less likely to be affected."),
    (200.0, 0xff1f1f, "Unhealthy", "Everyone may begin to experience health effects. Sensitive groups may experience more serious effects."),
    (300.0, 0x8f3f97, "Very Unhealthy", "Health alert — everyone may experience serious health effects."),
    (500.0, 0x7e0023, "Hazardous", "Health warning of emergency conditions. The entire population is likely to be affected."),
];

pub fn aqi_category(aqi: f64) -> (f64, u32, &'static str, &'static str) {
    *AQI_SCALE.iter().find(|s| aqi <= s.0).unwrap_or(&AQI_SCALE[5])
}

pub fn severity_hue(s: &str) -> u32 {
    match s {
        "Extreme" => 0xe5484d,
        "Severe" => 0xf07a2c,
        "Moderate" => 0xe8b22a,
        "Minor" => 0x4f8ef5,
        _ => 0x8a94a6,
    }
}

pub fn moon_phase(now: DateTime<Local>) -> (&'static str, i64, f64) {
    let known_new = chrono::Utc.with_ymd_and_hms(2000, 1, 6, 18, 14, 0).unwrap();
    let synodic = 29.53058867;
    let days = (now.with_timezone(&chrono::Utc) - known_new).num_seconds() as f64 / 86400.0;
    let phase = (days % synodic / synodic).rem_euclid(1.0);
    let names = [
        "New Moon", "Waxing Crescent", "First Quarter", "Waxing Gibbous",
        "Full Moon", "Waning Gibbous", "Last Quarter", "Waning Crescent", "New Moon",
    ];
    let name = names[(((phase + 1.0 / 16.0) * 8.0).floor() as usize).min(8)];
    let illum = (((1.0 - (2.0 * std::f64::consts::PI * phase).cos()) / 2.0) * 100.0).round() as i64;
    // Shadow disc offset: slides off to the left while waxing, back in from the right while waning.
    let off = if phase < 0.5 { -phase * 2.0 } else { (1.0 - phase) * 2.0 };
    (name, illum, off)
}

/* ------------------------------------------------------------- formatting */

pub fn local(ms: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(ms).single().unwrap_or_else(Local::now)
}

pub fn time_str(ms: i64) -> String {
    local(ms).format("%-I:%M %p").to_string()
}

fn hour_str(ms: i64) -> String {
    local(ms).format("%-I%p").to_string()
}

fn n0(v: Option<f64>) -> String {
    v.map(|x| format!("{}", x.round() as i64)).unwrap_or_else(|| "—".into())
}

/// Precipitation amount for small labels ("0.04 in", "1.2 mm"), or None when there's none.
/// Narrow cards drop the unit; "Trace" is the standard word for a measurable-but-tiny amount.
pub fn precip_amount(v: Option<f64>, metric: bool, compact: bool) -> Option<String> {
    let v = v.filter(|v| *v > 0.0)?;
    let (min, unit) = if metric { (0.1, "mm") } else { (0.01, "in") };
    if v < min {
        return Some(if compact { "Trace".into() } else { format!("<{min} {unit}") });
    }
    let n = if metric { if v < 10.0 { format!("{v:.1}") } else { format!("{}", v.round()) } } else { format!("{v:.2}") };
    Some(if compact { n } else { format!("{n} {unit}") })
}

/// The precipitation line on hourly cards and 7-day rows: the amount when there is
/// some, nothing when it's dry. NWS gives no amounts, so there the chance stands in.
fn precip_label(amount: Option<f64>, prob: Option<f64>, metric: bool, compact: bool) -> SharedString {
    precip_amount(amount, metric, compact)
        .or_else(|| (amount.is_none() && prob.unwrap_or(0.0) > 10.0).then(|| format!("{}%", prob.unwrap_or(0.0))))
        .unwrap_or_default()
        .into()
}

pub fn current_hour_index(hours: &[Hour]) -> usize {
    let now = Local::now().timestamp_millis();
    hours.iter().rposition(|h| h.time <= now).unwrap_or(0)
}

struct Ctx<'a> {
    primary: Rgb,
    dark: bool,
    s: &'a Settings,
}

impl Ctx<'_> {
    fn sem(&self, hue: u32) -> Sem {
        semantic(hue, self.primary, self.dark)
    }
    fn tint(&self, hue: u32) -> Tint {
        tint(self.sem(hue))
    }
    fn tu(&self) -> &'static str {
        if self.s.metric() { "°C" } else { "°F" }
    }
    fn su(&self) -> &'static str {
        if self.s.metric() { "km/h" } else { "mph" }
    }
    fn du(&self) -> &'static str {
        if self.s.metric() { "km" } else { "mi" }
    }
    fn pu(&self) -> &'static str {
        if self.s.metric() { "mm" } else { "in" }
    }
    #[allow(clippy::too_many_arguments)]
    fn tile(&self, key: &str, icon_name: &str, hue: u32, label: &str, value: String, sub: String, value_hue: Option<u32>, clickable: bool) -> InfoTile {
        InfoTile {
            key: key.into(),
            icon: icon(&format!("{icon_name}-fill")),
            label: label.into(),
            value: value.into(),
            sub: sub.into(),
            tint: self.tint(hue),
            value_color: value_hue.map(|h| self.sem(h).color).unwrap_or_default(),
            has_value_color: value_hue.is_some(),
            clickable,
        }
    }
}

/* ------------------------------------------------------------- per-widget */

pub fn alert_items(alerts: &[Alert], primary: Rgb, dark: bool) -> Vec<AlertItem> {
    alerts
        .iter()
        .map(|a| {
            let until = a.end.map(|e| format!("Until {}", local(e).format("%a, %b %-d at %-I:%M %p"))).unwrap_or_default();
            let certainty = if a.certainty != "Unknown" && !a.certainty.is_empty() { format!(" · {}", a.certainty) } else { String::new() };
            AlertItem {
                title: a.title.clone().into(),
                severity: if a.severity == "Unknown" { "Alert".into() } else { a.severity.clone().into() },
                until: format!("{until}{certainty}").into(),
                headline: a.headline.clone().into(),
                description: a.description.trim().to_string().into(),
                instruction: a.instruction.trim().to_string().into(),
                tint: tint(semantic(severity_hue(&a.severity), primary, dark)),
            }
        })
        .collect()
}

fn hour_tiles(c: &Ctx, h: &Hour) -> Vec<InfoTile> {
    let mut v = vec![];
    if let Some(f) = h.feels_like {
        v.push(c.tile("feels", "thermostat", 0xa78bfa, "Feels Like", format!("{}{}", f.round(), c.tu()), String::new(), None, false));
    }
    if let Some(p) = h.precip_prob {
        v.push(c.tile("pop", "water_drop", 0x4f8ef5, "Precip. Chance", format!("{p}%"), String::new(), None, false));
    }
    if let Some(a) = h.precipitation.filter(|a| *a > 0.0) {
        v.push(c.tile("amt", "rainy", 0x4f8ef5, "Precip. Amount", format!("{a} {}", c.pu()), String::new(), None, false));
    }
    if let Some(uv) = h.uv_index {
        let (l, hue, _) = uv_info(uv);
        v.push(c.tile("uv", "sunny", 0xf2b705, "UV Index", format!("{} · {l}", uv.round()), String::new(), Some(hue), false));
    }
    if let Some(w) = h.wind_speed {
        let dir = h.wind_direction_label.clone().unwrap_or_default();
        v.push(c.tile("wind", "air", 0x7d8ba3, "Wind", format!("{dir} {w} {}", c.su()).trim().to_string(), String::new(), None, false));
    }
    if let Some(hu) = h.humidity {
        v.push(c.tile("hum", "humidity_percentage", 0x3fbf9f, "Humidity", format!("{hu}%"), String::new(), None, false));
    }
    if let Some(p) = h.pressure {
        v.push(c.tile("pres", "compress", 0x3fbf5f, "Pressure", format!("{p} hPa"), String::new(), None, false));
    }
    if let Some(vis) = h.visibility {
        v.push(c.tile("vis", "visibility", 0xa78bfa, "Visibility", format!("{vis} {}", c.du()), String::new(), None, false));
    }
    v
}

fn day_item(c: &Ctx, i: usize, d: &Day, hourly: &[Hour], lo: f64, range: f64) -> DayItem {
    let start = local(d.date).date_naive();
    let all: Vec<&Hour> = hourly.iter().filter(|h| local(h.time).date_naive() == start).collect();
    let now_floor = Local::now().with_minute(0).and_then(|t| t.with_second(0)).map(|t| t.timestamp_millis()).unwrap_or(0);
    let is_today = start == Local::now().date_naive();
    let hours: Vec<MiniHour> = all
        .iter()
        .filter(|h| !is_today || h.time >= now_floor)
        .map(|h| {
            let v = visual(h.condition_code, h.is_day);
            MiniHour {
                label: hour_str(h.time).to_lowercase().into(),
                icon: icon(&format!("{}-fill", v.icon)),
                tint: c.tint(v.hue),
                precip: precip_label(h.precipitation, h.precip_prob, c.s.metric(), true),
                temp: format!("{}°", n0(h.temp)).into(),
            }
        })
        .collect();
    let avg = |vals: Vec<f64>| if vals.is_empty() { None } else { Some((vals.iter().sum::<f64>() / vals.len() as f64).round()) };
    let humidity = avg(all.iter().filter_map(|h| h.humidity).collect());
    let pressure = avg(all.iter().filter_map(|h| h.pressure).collect());
    let uv = d.uv_index_max.or_else(|| all.iter().filter_map(|h| h.uv_index).reduce(f64::max));
    let feels_hi = d.feels_max.or_else(|| all.iter().filter_map(|h| h.feels_like).reduce(f64::max));
    let feels_lo = d.feels_min.or_else(|| all.iter().filter_map(|h| h.feels_like).reduce(f64::min));
    let mut details = vec![];
    if let Some(w) = d.wind_speed_max {
        let g = d.wind_gusts_max.map(|g| format!("Gusts {g} {}", c.su())).unwrap_or_default();
        details.push(c.tile("wind", "air", 0x7d8ba3, "Max Wind", format!("{w} {}", c.su()), g, None, false));
    }
    if let Some(u) = uv {
        let (l, hue, _) = uv_info(u);
        details.push(c.tile("uv", "sunny", 0xf2b705, "UV Index", format!("{} — {l}", u.round()), String::new(), Some(hue), false));
    }
    if let Some(p) = d.precip_prob {
        let sum = d.precip_sum.unwrap_or(0.0);
        let (val, sub) = if sum > 0.0 { (format!("{sum} {}", c.pu()), format!("{p}% chance")) } else { (format!("{p}%"), String::new()) };
        details.push(c.tile("precip", "rainy", 0x4f8ef5, "Precipitation", val, sub, None, false));
    }
    if let Some(sr) = d.sunrise {
        details.push(c.tile("rise", "wb_twilight", 0xf2b705, "Sunrise", time_str(sr), String::new(), None, false));
    }
    if let Some(ss) = d.sunset {
        details.push(c.tile("set", "bedtime", 0xf07a2c, "Sunset", time_str(ss), String::new(), None, false));
    }
    if let Some(h) = humidity {
        details.push(c.tile("hum", "humidity_percentage", 0x4f8ef5, "Avg Humidity", format!("{h}%"), String::new(), None, false));
    }
    if let Some(p) = pressure {
        details.push(c.tile("pres", "compress", 0x3fbf5f, "Avg Pressure", format!("{p} hPa"), String::new(), None, false));
    }
    if let Some(f) = feels_hi {
        let sub = feels_lo.map(|l| format!("Low {}{}", l.round(), c.tu())).unwrap_or_default();
        details.push(c.tile("feels", "thermostat", 0xa78bfa, "Feels Like", format!("{}{}", f.round(), c.tu()), sub, None, false));
    }
    let v = visual(d.condition_code, true);
    let (mn, mx) = (d.temp_min.unwrap_or(lo), d.temp_max.unwrap_or(lo + range));
    DayItem {
        name: if i == 0 { "Today".into() } else { local(d.date).format("%a").to_string().into() },
        icon: icon(&format!("{}-fill", v.icon)),
        tint: c.tint(v.hue),
        pop: precip_label(d.precip_sum, d.precip_prob, c.s.metric(), false),
        lo: format!("{}°", n0(d.temp_min)).into(),
        hi: format!("{}°", n0(d.temp_max)).into(),
        bar_left: ((mn - lo) / range) as f32,
        bar_width: (((mx - mn) / range) as f32).max(0.04),
        hours: model(hours),
        details: model(details),
    }
}

fn explain_feels(delta: i64, d: &WeatherData) -> String {
    let cu = &d.current;
    if delta.abs() < 3 {
        "Feels about the same as the actual temperature.".into()
    } else if delta < 0 {
        if cu.wind_speed.unwrap_or(0.0) >= 10.0 {
            format!("Wind is making it feel {}° cooler.", delta.abs())
        } else {
            format!("Feels {}° cooler than the actual temperature.", delta.abs())
        }
    } else if cu.humidity.unwrap_or(0.0) >= 60.0 {
        format!("Humidity is making it feel {delta}° warmer.")
    } else {
        format!("Feels {delta}° warmer than the actual temperature.")
    }
}

/* ------------------------------------------------------------- apply */

pub fn apply(app: &crate::AppWindow, d: &WeatherData, alerts: &[Alert], s: &Settings, primary: Rgb, dark: bool) {
    use slint::ComponentHandle;
    let w = app.global::<crate::Weather>();
    let c = Ctx { primary, dark, s };
    let cu = &d.current;
    let today = d.daily.first();

    w.set_has_data(true);
    w.set_source(if d.source == "nws" { if d.nws_fallback { "NWS (fallback)" } else { "NWS" } } else if d.nws_fallback { "Open-Meteo (fallback)" } else { "Open-Meteo" }.into());
    w.set_notice(d.notice.clone().unwrap_or_default().into());
    w.set_updated(
        format!(
            "{}{} · updated {}",
            if d.source == "nws" { "National Weather Service" } else { "Open-Meteo" },
            if d.nws_fallback { " (NWS unavailable here)" } else { "" },
            time_str(d.fetched_at)
        )
        .into(),
    );

    // Hero
    let v = visual(cu.condition_code, cu.is_day);
    w.set_temp(n0(cu.temp).into());
    w.set_unit(c.tu().into());
    w.set_condition(if cu.condition.is_empty() { v.label.into() } else { cu.condition.clone().into() });
    w.set_hero_icon(icon(&format!("{}-fill", v.icon)));
    w.set_hero_shape(v.shape.into());
    w.set_hero_tint(c.tint(v.hue));
    let wind_mph = cu.wind_speed.unwrap_or(0.0) / if s.metric() { 1.609 } else { 1.0 };
    let lat = s.location.as_ref().map(|l| l.lat).unwrap_or(0.0);
    w.set_scene(crate::scene::info(cu.condition_code, cu.is_day, wind_mph, primary, dark, &s.scene_season, lat));
    w.set_feels(cu.feels_like.map(|f| format!("Feels {}°", f.round())).unwrap_or_default().into());
    w.set_hi(today.map(|t| format!("{}°", n0(t.temp_max))).unwrap_or_default().into());
    w.set_lo(today.map(|t| format!("{}°", n0(t.temp_min))).unwrap_or_default().into());

    // Widget order
    let ids: Vec<SharedString> = s.widgets.iter().filter(|w| w.enabled).map(|w| w.id.clone().into()).collect();
    w.set_widgets(model(ids));

    // Alerts (prefer the live NWS point alerts)
    let list = if alerts.is_empty() { &d.alerts } else { alerts };
    w.set_alerts(model(alert_items(list, primary, dark)));

    // Hourly
    let start = current_hour_index(&d.hourly);
    let hours: Vec<&Hour> = d.hourly.iter().skip(start).take(24).collect();
    let temps: Vec<f64> = hours.iter().filter_map(|h| h.temp).collect();
    let (tmin, tmax) = (temps.iter().cloned().fold(f64::MAX, f64::min), temps.iter().cloned().fold(f64::MIN, f64::max));
    w.set_hourly(model(
        hours
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let v = visual(h.condition_code, h.is_day);
                HourItem {
                    label: if i == 0 { "Now".into() } else { hour_str(h.time).into() },
                    icon: icon(&format!("{}-fill", v.icon)),
                    tint: c.tint(v.hue),
                    precip: precip_label(h.precipitation, h.precip_prob, s.metric(), true),
                    temp: format!("{}°", n0(h.temp)).into(),
                    lift: if tmax > tmin { ((h.temp.unwrap_or(tmin) - tmin) / (tmax - tmin)) as f32 } else { 0.5 },
                    index: (start + i) as i32,
                }
            })
            .collect(),
    ));

    // Daily
    let lo = d.daily.iter().filter_map(|x| x.temp_min).fold(f64::MAX, f64::min);
    let hi = d.daily.iter().filter_map(|x| x.temp_max).fold(f64::MIN, f64::max);
    let range = (hi - lo).max(1.0);
    w.set_day_count_title(format!("{}-Day Forecast", d.daily.len()).into());
    w.set_daily(model(d.daily.iter().enumerate().map(|(i, day)| day_item(&c, i, day, &d.hourly, lo, range)).collect()));

    // Sun
    let sunrise = cu.sunrise.or(today.and_then(|t| t.sunrise));
    let sunset = cu.sunset.or(today.and_then(|t| t.sunset));
    w.set_sunrise(sunrise.map(time_str).unwrap_or_default().into());
    w.set_sunset(sunset.map(time_str).unwrap_or_default().into());

    // Details
    let aq = d.air_quality.clone().unwrap_or_default();
    let us_aqi = aq["us_aqi"].as_f64();
    let pu = c.pu();
    let precip_value = today
        .and_then(|t| t.precip_sum)
        .map(|p| format!("{p} {pu}"))
        .or(cu.precipitation.map(|p| format!("{p} {pu}")))
        .or(cu.precip_prob.map(|p| format!("{p}% chance")))
        .unwrap_or_else(|| "—".into());
    let uv = cu.uv_index.map(uv_info);
    let mut details = vec![
        c.tile("humidity", "humidity_percentage", 0x4f8ef5, "Humidity", cu.humidity.map(|h| format!("{h}%")).unwrap_or("—".into()), String::new(), None, false),
        c.tile(
            "wind", "air", 0x7d8ba3, "Wind",
            cu.wind_speed.map(|w| format!("{} {w} {}", cu.wind_direction_label.clone().unwrap_or_default(), c.su()).trim().to_string()).unwrap_or("—".into()),
            cu.wind_gusts.map(|g| format!("Gusts {g} {}", c.su())).unwrap_or_default(), None, false,
        ),
        c.tile("visibility", "visibility", 0xa78bfa, "Visibility", cu.visibility.map(|v| format!("{v} {}", c.du())).unwrap_or("—".into()), String::new(), None, false),
        c.tile("pressure", "compress", 0x3fbf5f, "Pressure", cu.pressure.map(|p| format!("{p} hPa")).unwrap_or("—".into()), String::new(), None, false),
        c.tile("dewPoint", "dew_point", 0x3fbf9f, "Dew Point", cu.dew_point.map(|p| format!("{p}{}", c.tu())).unwrap_or("—".into()), String::new(), None, false),
        c.tile("uvIndex", "sunny", 0xf2b705, "UV Index", match (cu.uv_index, uv) { (Some(u), Some((l, ..))) => format!("{u} {l}"), _ => "—".into() }, String::new(), uv.map(|u| u.1), false),
        c.tile("cloudCover", "cloud", 0x7d8ba3, "Cloud Cover", cu.cloud_cover.map(|p| format!("{p}%")).unwrap_or("—".into()), String::new(), None, false),
        c.tile("precip", "rainy", 0x4f8ef5, "Precip. Today", precip_value, String::new(), None, true),
    ];
    if let Some(a) = us_aqi {
        let (_, hue, label, _) = aqi_category(a);
        details.push(c.tile("aqi", "masks", 0x7d8ba3, "Air Quality", format!("{a} {}", label.replace("Unhealthy for Sensitive Groups", "Sensitive")), String::new(), Some(hue), false));
    }
    details.retain(|t| s.detail_visible(&t.key) && (t.value != "—" || t.key == "humidity" || t.key == "uvIndex"));
    w.set_details(model(details));

    // Air quality widget
    w.set_has_aqi(us_aqi.is_some());
    if let Some(a) = us_aqi {
        let (_, hue, label, desc) = aqi_category(a);
        w.set_aqi_value(format!("{a}").into());
        w.set_aqi_label(label.into());
        w.set_aqi_desc(desc.into());
        w.set_aqi_tint(c.tint(hue));
        w.set_aqi_pct((a / 300.0).min(1.0) as f32);
        let pol: Vec<KeyValue> = [("pm2_5", "PM2.5"), ("pm10", "PM10"), ("ozone", "Ozone"), ("nitrogen_dioxide", "NO₂")]
            .iter()
            .filter_map(|(k, l)| aq[*k].as_f64().map(|v| KeyValue { key: (*l).into(), value: format!("{} µg/m³", v.round()).into() }))
            .collect();
        w.set_aqi_pollutants(model(if s.aqi_show_pollutants { pol } else { vec![] }));
    }

    // Wind compass
    w.set_has_wind(cu.wind_speed.is_some() && cu.wind_direction.is_some());
    w.set_wind_speed(n0(cu.wind_speed).into());
    w.set_wind_unit(c.su().into());
    w.set_wind_from(format!("From {}", cu.wind_direction_label.clone().unwrap_or_default()).into());
    w.set_wind_gusts(cu.wind_gusts.map(|g| format!("Gusts {g} {}", c.su())).unwrap_or_default().into());
    w.set_wind_deg(cu.wind_direction.unwrap_or(0.0) as f32);

    // Feels like
    w.set_has_feels(cu.temp.is_some() && cu.feels_like.is_some());
    if let (Some(t), Some(f)) = (cu.temp, cu.feels_like) {
        w.set_feels_actual(format!("{}{}", t.round(), c.tu()).into());
        w.set_feels_value(format!("{}{}", f.round(), c.tu()).into());
        w.set_feels_desc(explain_feels((f - t).round() as i64, d).into());
    }

    // Precipitation outlook (next 8 hours)
    w.set_precip_bars(model(
        d.hourly
            .iter()
            .skip(start)
            .take(8)
            .map(|h| {
                let p = h.precip_prob.unwrap_or(0.0);
                Bar { label: hour_str(h.time).into(), value: format!("{p}%").into(), pct: (p / 100.0) as f32, past: false, amount: "".into() }
            })
            .collect(),
    ));

    // Daylight
    let now = Local::now().timestamp_millis();
    w.set_has_daylight(sunrise.is_some() && sunset.is_some());
    if let (Some(sr), Some(ss)) = (sunrise, sunset) {
        let total = ss - sr;
        let mins = total / 60000;
        w.set_daylight_total(format!("{}h {}m of daylight", mins / 60, mins % 60).into());
        w.set_daylight_pct((((now - sr) as f64 / total as f64).clamp(0.0, 1.0)) as f32);
        let is_day = now >= sr && now <= ss;
        w.set_is_daytime(is_day);
        w.set_daylight_note(if is_day { "" } else if now < sr { "Before sunrise" } else { "After sunset" }.into());
    }

    // UV widget
    w.set_has_uv(cu.uv_index.is_some());
    if let Some(u) = cu.uv_index {
        let (l, hue, tip) = uv_info(u);
        w.set_uv_value(format!("{}", (u * 10.0).round() / 10.0).into());
        w.set_uv_label(l.into());
        w.set_uv_tip(tip.into());
        w.set_uv_tint(c.tint(hue));
        w.set_uv_pct((u / 11.0).min(1.0) as f32);
    }

    // Moon
    let (name, illum, off) = moon_phase(Local::now());
    w.set_moon_name(name.into());
    w.set_moon_illum(format!("{illum}% illuminated").into());
    w.set_moon_offset(off as f32);

    // Today's outlook
    let metric = s.metric();
    let mut tips: Vec<(&str, u32, &str)> = vec![];
    let next6 = d.hourly.iter().skip(start).take(6);
    if cu.precip_prob.unwrap_or(0.0) >= 40.0 || cu.precipitation.unwrap_or(0.0) > 0.0 || next6.clone().any(|h| h.precip_prob.unwrap_or(0.0) >= 50.0) {
        tips.push(("umbrella", 0x4f8ef5, "Bring an umbrella"));
    }
    if cu.uv_index.unwrap_or(0.0) >= 6.0 {
        tips.push(("sunny", 0xf2b705, "High UV — wear sunscreen"));
    }
    if cu.wind_gusts.or(cu.wind_speed).unwrap_or(0.0) >= if metric { 48.0 } else { 30.0 } {
        tips.push(("air", 0x7d8ba3, "Windy — secure loose objects"));
    }
    if us_aqi.unwrap_or(0.0) >= 100.0 {
        tips.push(("masks", 0xf07a2c, "Poor air quality — limit outdoor exertion"));
    }
    if let Some(t) = cu.temp {
        if t <= if metric { 0.0 } else { 32.0 } {
            tips.push(("ac_unit", 0x5fb4e8, "Freezing — bundle up"));
        } else if t >= if metric { 32.0 } else { 90.0 } {
            tips.push(("emergency_heat", 0xe5484d, "Very hot — stay hydrated"));
        }
    }
    if tips.is_empty() {
        tips.push(("check_circle", 0x3fbf5f, "Great day to be outside"));
    }
    w.set_tips(model(tips.into_iter().map(|(i, h, t)| Tip { icon: icon(&format!("{i}-fill")), text: t.into(), tint: c.tint(h) }).collect()));

    // Graphs
    let next: Vec<&Hour> = d.hourly.iter().skip(start).take(25).collect();
    let temp_chart = temp_chart(&c, &next);
    w.set_has_temp_chart(temp_chart.is_some());
    if let Some(ch) = temp_chart {
        w.set_temp_chart(ch);
    }
    let wind_chart = wind_chart(&c, &next);
    w.set_has_wind_chart(wind_chart.is_some());
    if let Some(ch) = wind_chart {
        w.set_wind_chart(ch);
    }

    // Precipitation dialog data
    let today_date = Local::now().date_naive();
    let today_hours: Vec<&Hour> = d.hourly.iter().filter(|h| local(h.time).date_naive() == today_date).collect();
    let total = today.and_then(|t| t.precip_sum).or_else(|| {
        let v: Vec<f64> = today_hours.iter().filter_map(|h| h.precipitation).collect();
        if v.is_empty() { None } else { Some(v.iter().sum()) }
    });
    let peak = today_hours.iter().filter_map(|h| h.precip_prob).fold(today.and_then(|t| t.precip_prob).unwrap_or(0.0), f64::max);
    w.set_precip_total(total.map(|t| format!("{t:.2} {pu}")).unwrap_or("—".into()).into());
    w.set_precip_peak(format!("{peak}%").into());
    w.set_precip_hours(model(
        today_hours
            .iter()
            .map(|h| {
                let p = h.precip_prob.unwrap_or(0.0);
                Bar {
                    label: hour_str(h.time).into(),
                    value: if p > 0.0 { format!("{p}%").into() } else { "".into() },
                    pct: if p > 0.0 { (p / 100.0).max(0.06) as f32 } else { 0.0 },
                    past: h.time < now,
                    amount: h.precipitation.filter(|a| *a > 0.0).map(|a| format!("{a}")).unwrap_or_default().into(),
                }
            })
            .collect(),
    ));
}

/// Fill the hour-detail dialog for one hourly entry.
pub fn apply_hour(app: &crate::AppWindow, h: &Hour, s: &Settings, primary: Rgb, dark: bool) {
    use slint::ComponentHandle;
    let w = app.global::<crate::Weather>();
    let c = Ctx { primary, dark, s };
    let v = visual(h.condition_code, h.is_day);
    w.set_hour_time(time_str(h.time).into());
    w.set_hour_date(local(h.time).format("%A, %b %-d").to_string().into());
    w.set_hour_temp(format!("{}{}", n0(h.temp), c.tu()).into());
    w.set_hour_condition(if h.condition.is_empty() { v.label.into() } else { h.condition.clone().into() });
    w.set_hour_icon(icon(&format!("{}-fill", v.icon)));
    w.set_hour_shape(v.shape.into());
    w.set_hour_tint(c.tint(v.hue));
    w.set_hour_tiles(model(hour_tiles(&c, h)));
}

/* ------------------------------------------------------------- graphs */

// A small hourly chart: one y-axis shared by every line (same unit), plus an
// optional strip of bars underneath for a second measure on its own 0–100 scale
// (never a second y-axis on the same plot). Paths are in a 320 × 132 viewbox.
const VB_W: f64 = 320.0;
const VB_H: f64 = 132.0;

struct Series {
    label: &'static str,
    values: Vec<Option<f64>>,
    dashed: bool,
    area: bool,
}

fn chart(series: Vec<Series>, strip: Option<(&'static str, Vec<Option<f64>>)>, times: &[i64], fmt: &dyn Fn(f64) -> String, arrows: Option<Vec<Option<f64>>>, headline: String, footer: String) -> Chart {
    let n = times.len().max(2);
    let all: Vec<f64> = series.iter().flat_map(|s| s.values.iter().flatten().copied()).collect();
    let (mut lo, mut hi) = (all.iter().cloned().fold(f64::MAX, f64::min), all.iter().cloned().fold(f64::MIN, f64::max));
    if hi - lo < 4.0 {
        let mid = (hi + lo) / 2.0;
        lo = mid - 2.0;
        hi = mid + 2.0;
    }
    let span = hi - lo;
    lo -= span * 0.12;
    hi += span * 0.12;
    let fy = |v: f64| (hi - v) / (hi - lo); // 0..1 from the top
    let fx = |i: usize| i as f64 / (n - 1) as f64;
    let pts = |vals: &[Option<f64>]| -> Vec<Vec<(f64, f64)>> {
        // Runs of consecutive values; a gap starts a new run.
        let mut runs: Vec<Vec<(f64, f64)>> = vec![];
        let mut pen = false;
        for (i, v) in vals.iter().enumerate() {
            match v {
                Some(v) => {
                    if !pen {
                        runs.push(vec![]);
                    }
                    runs.last_mut().unwrap().push((fx(i) * VB_W, fy(*v) * VB_H));
                    pen = true;
                }
                None => pen = false,
            }
        }
        runs
    };
    let solid = |runs: &[Vec<(f64, f64)>]| {
        let mut d = String::new();
        for r in runs {
            for (k, (x, y)) in r.iter().enumerate() {
                d.push_str(&format!("{}{x:.1} {y:.1} ", if k == 0 { "M" } else { "L" }));
            }
        }
        d
    };
    // Slint paths have no dash pattern, so dashes are separate segments.
    let dashed = |runs: &[Vec<(f64, f64)>]| {
        let (on, off): (f64, f64) = (5.0, 4.0);
        let mut d = String::new();
        for r in runs {
            let mut drawing = true;
            let mut left = on;
            for w in r.windows(2) {
                let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
                let mut t = 0.0;
                while t < len {
                    let step = left.min(len - t);
                    let (ax, ay) = (x0 + (x1 - x0) * t / len, y0 + (y1 - y0) * t / len);
                    let (bx, by) = (x0 + (x1 - x0) * (t + step) / len, y0 + (y1 - y0) * (t + step) / len);
                    if drawing {
                        d.push_str(&format!("M{ax:.1} {ay:.1} L{bx:.1} {by:.1} "));
                    }
                    t += step;
                    left -= step;
                    if left <= 1e-6 {
                        drawing = !drawing;
                        left = if drawing { on } else { off };
                    }
                }
            }
        }
        d
    };
    let lines = series
        .iter()
        .map(|s| {
            let runs = pts(&s.values);
            let first = s.values.iter().position(Option::is_some);
            let last = s.values.iter().rposition(Option::is_some);
            let area = match (s.area, first, last) {
                (true, Some(f), Some(l)) => format!("{}L{:.1} {VB_H} L{:.1} {VB_H} Z", solid(&runs), fx(l) * VB_W, fx(f) * VB_W),
                _ => String::new(),
            };
            ChartLine { label: s.label.into(), path: (if s.dashed { dashed(&runs) } else { solid(&runs) }).into(), area: area.into(), dashed: s.dashed }
        })
        .collect::<Vec<_>>();
    let ticks = [(lo + (hi - lo) * 0.15).ceil(), ((lo + hi) / 2.0).round(), (hi - (hi - lo) * 0.15).floor()];
    let yticks = ticks.iter().map(|t| ChartTick { label: fmt(*t).into(), pos: fy(*t) as f32 }).collect::<Vec<_>>();
    let xticks = (0..n - 1)
        .step_by(3)
        .map(|i| ChartTick { label: if i == 0 { "Now".into() } else { local(times[i]).format("%-I%P").to_string().into() }, pos: fx(i) as f32 })
        .collect::<Vec<_>>();
    let strip_vals = strip.as_ref().map(|s| s.1.clone());
    let points = (0..times.len())
        .map(|i| ChartPoint {
            x: fx(i) as f32,
            ys: model(series.iter().map(|s| s.values[i].map(|v| fy(v) as f32).unwrap_or(-1.0)).collect()),
            time: if i == 0 { "Now".into() } else { local(times[i]).format("%a %-I %p").to_string().into() },
            values: model(series.iter().map(|s| s.values[i].map(fmt).unwrap_or("—".into()).into()).collect::<Vec<SharedString>>()),
            strip: strip_vals.as_ref().and_then(|v| v[i]).map(|v| (v / 100.0).clamp(0.0, 1.0) as f32).unwrap_or(0.0),
            strip_value: strip_vals.as_ref().and_then(|v| v[i]).map(|v| format!("{v}%")).unwrap_or("—".into()).into(),
            arrow: arrows.as_ref().and_then(|a| if i % 3 == 0 && i + 1 < times.len() { a[i] } else { None }).map(|d| ((d + 180.0) % 360.0) as f32).unwrap_or(-1.0),
        })
        .collect::<Vec<_>>();
    Chart {
        headline: headline.into(),
        lines: model(lines),
        yticks: model(yticks),
        xticks: model(xticks),
        points: model(points),
        has_strip: strip.is_some(),
        strip_label: strip.as_ref().map(|s| s.0).unwrap_or("").into(),
        strip_unit: "%".into(),
        has_arrows: arrows.is_some(),
        footer: footer.into(),
    }
}

fn when(hours: &[&Hour], i: usize) -> String {
    if i == 0 { "now".into() } else { local(hours[i].time).format("%-I %p").to_string() }
}

fn temp_chart(c: &Ctx, hours: &[&Hour]) -> Option<Chart> {
    if hours.len() < 2 || hours.iter().all(|h| h.temp.is_none()) {
        return None;
    }
    let tu = c.tu();
    let mut series = vec![Series { label: "Temperature", values: hours.iter().map(|h| h.temp).collect(), dashed: false, area: true }];
    if hours.iter().any(|h| h.feels_like.is_some() && h.feels_like != h.temp) {
        series.push(Series { label: "Feels like", values: hours.iter().map(|h| h.feels_like).collect(), dashed: true, area: false });
    }
    let strip = hours.iter().any(|h| h.precip_prob.unwrap_or(0.0) > 0.0).then(|| ("Rain chance", hours.iter().map(|h| h.precip_prob).collect()));
    let temps: Vec<(f64, usize)> = hours.iter().enumerate().filter_map(|(i, h)| h.temp.map(|t| (t, i))).collect();
    let hi = temps.iter().cloned().fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a });
    let lo = temps.iter().cloned().fold((f64::MAX, 0), |a, b| if b.0 < a.0 { b } else { a });
    let headline = format!("High {}{tu} {} · Low {}{tu} {}", hi.0, when(hours, hi.1), lo.0, when(hours, lo.1));
    let times: Vec<i64> = hours.iter().map(|h| h.time).collect();
    Some(chart(series, strip, &times, &|v| format!("{}°", v.round()), None, headline, String::new()))
}

const DIRS: [&str; 16] = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];

fn wind_chart(c: &Ctx, hours: &[&Hour]) -> Option<Chart> {
    if hours.len() < 2 || hours.iter().all(|h| h.wind_speed.is_none()) {
        return None;
    }
    let su = c.su();
    let mut series = vec![Series { label: "Wind", values: hours.iter().map(|h| h.wind_speed).collect(), dashed: false, area: true }];
    let has_gusts = hours.iter().any(|h| h.wind_gusts.is_some());
    if has_gusts {
        series.push(Series { label: "Gusts", values: hours.iter().map(|h| h.wind_gusts).collect(), dashed: true, area: false });
    }
    let deg = |h: &Hour| h.wind_direction.or_else(|| h.wind_direction_label.as_deref().and_then(|l| DIRS.iter().position(|d| *d == l)).map(|i| i as f64 * 22.5));
    let peak = hours
        .iter()
        .enumerate()
        .filter_map(|(i, h)| if has_gusts { h.wind_gusts } else { h.wind_speed }.map(|v| (v, i)))
        .fold((-1.0, 0), |a, b| if b.0 > a.0 { b } else { a });
    let headline = format!(
        "{} {} {su} {}",
        if has_gusts { "Strongest gusts" } else { "Strongest wind" },
        peak.0,
        if peak.1 == 0 { "now".to_string() } else { format!("around {}", local(hours[peak.1].time).format("%-I %p")) }
    );
    let times: Vec<i64> = hours.iter().map(|h| h.time).collect();
    let arrows = Some(hours.iter().map(|h| deg(h)).collect());
    Some(chart(series, None, &times, &|v| format!("{}", v.round()), arrows, headline, format!("{su} · arrows show where the wind is blowing")))
}

/* ------------------------------------------------------------- rain in the next hour */

/// Per-15-minute intensity bands, in the user's units (in or mm).
pub fn rain_bands(metric: bool) -> (f64, f64, f64) {
    if metric { (0.2, 0.7, 2.0) } else { (0.01, 0.03, 0.08) }
}

fn intensity(v: f64, metric: bool) -> &'static str {
    let (_, moderate, heavy) = rain_bands(metric);
    if v >= heavy { "Heavy" } else if v >= moderate { "Moderate" } else { "Light" }
}

/// Fill the "Rain in the Next Hour" widget. `None` while the first nowcast loads.
pub fn apply_rain(app: &crate::AppWindow, nowcast: Option<&Nowcast>, s: &Settings) {
    use slint::ComponentHandle;
    let w = app.global::<crate::Weather>();
    let Some(nc) = nowcast else {
        w.set_rain_status("loading".into());
        return;
    };
    let metric = s.metric();
    let now = Local::now().timestamp_millis();
    // Start at the 15-minute step that contains "now"; show two hours.
    let steps: Vec<_> = nc.steps.iter().filter(|st| st.time + 15 * 60_000 > now).take(9).collect();
    if steps.len() < 2 {
        w.set_rain_status("none".into());
        return;
    }
    let (wet, moderate, heavy) = rain_bands(metric);
    let is_wet = |p: f64| p >= wet;
    let snowy = steps.iter().any(|st| is_wet(st.precip) && st.snow);
    let what = if snowy { "snow" } else { "rain" };
    let peak = steps.iter().map(|st| st.precip).fold(0.0, f64::max);
    let kind = format!("{} {what}", intensity(peak, metric));
    let (icon_name, text, wet_now) = if is_wet(steps[0].precip) {
        let ic = if snowy { "weather_snowy" } else { "rainy" };
        match steps.iter().position(|st| !is_wet(st.precip)) {
            None => (ic, format!("{kind} for the next 2 hours"), true),
            Some(k) => (ic, format!("{kind} stopping around {}", time_str(steps[k].time)), true),
        }
    } else if let Some(st) = steps.iter().find(|st| is_wet(st.precip)) {
        (if snowy { "weather_snowy" } else { "rainy_light" }, format!("{kind} starting around {}", time_str(st.time)), true)
    } else {
        ("umbrella", "No rain expected for the next 2 hours".to_string(), false)
    };
    // Bars scale to "heavy" so light rain still reads as light.
    let top = steps.iter().map(|st| st.precip).fold(heavy * 1.25, f64::max);
    let pct = |v: f64| if v <= 0.0 { 0.0 } else { (v / top).max(0.06) as f32 };
    let pu = if metric { "mm" } else { "in" };
    w.set_rain_bars(model(
        steps
            .iter()
            .map(|st| RainBar {
                pct: pct(st.precip),
                snow: st.snow,
                detail: format!(
                    "{} · {}{}",
                    time_str(st.time),
                    if st.precip > 0.0 { format!("{} {}, {} {pu}", intensity(st.precip, metric), if st.snow { "snow" } else { "rain" }, st.precip) } else { "Dry".into() },
                    st.prob.map(|p| format!(" · {p}% chance")).unwrap_or_default()
                )
                .into(),
            })
            .collect(),
    ));
    w.set_rain_heavy(pct(heavy));
    w.set_rain_moderate(pct(moderate));
    w.set_rain_icon(icon(&format!("{icon_name}-fill")));
    w.set_rain_text(text.into());
    w.set_rain_wet(wet_now);
    w.set_rain_foot(format!("15-minute forecast · updated {}", ago(nc.fetched_at)).into());
    w.set_rain_status("ready".into());
}

/// "just now", "3 minutes ago", "2 hours ago".
pub fn ago(ms: i64) -> String {
    let mins = (Local::now().timestamp_millis() - ms).max(0) / 60_000;
    match mins {
        0 => "just now".into(),
        1 => "1 minute ago".into(),
        m if m < 60 => format!("{m} minutes ago"),
        m if m < 120 => "1 hour ago".into(),
        m => format!("{} hours ago", m / 60),
    }
}

/* ------------------------------------------------------------- historical climate */

/// Fill the "Historical Climate" widget: today's normals and records.
pub fn apply_climate(app: &crate::AppWindow, days: Option<&[ClimateDay]>, failed: bool, d: Option<&WeatherData>, s: &Settings) {
    use chrono::Datelike;
    use slint::ComponentHandle;
    let w = app.global::<crate::Weather>();
    if failed {
        w.set_climate_status("error".into());
        return;
    }
    let Some(days) = days else {
        w.set_climate_status("loading".into());
        return;
    };
    let now = Local::now();
    let Some(c) = days.get(crate::services::day_of_year(now.month(), now.day())).filter(|c| c.years > 0) else {
        w.set_climate_status("none".into());
        return;
    };
    let metric = s.metric();
    let t = |v: f64| if metric { v.round() } else { (v * 9.0 / 5.0 + 32.0).round() };
    let tu = if metric { "°C" } else { "°F" };
    let today = d.and_then(|d| d.daily.first());
    let (f_hi, f_lo) = (today.and_then(|x| x.temp_max), today.and_then(|x| x.temp_min));
    let (n_hi, n_lo, r_hi, r_lo) = (t(c.normal_high), t(c.normal_low), t(c.record_high), t(c.record_low));
    // Range strip from record low to record high (and today's forecast, if it's outside).
    let min = r_lo.min(f_lo.unwrap_or(r_lo));
    let max = r_hi.max(f_hi.unwrap_or(r_hi));
    let pos = |v: f64| ((v - min) / (max - min).max(1.0)) as f32;
    let mut line = String::new();
    if let Some(h) = f_hi {
        let diff = h - n_hi;
        line = if diff.abs() <= 2.0 {
            format!("Today’s high of {h}° is about normal.")
        } else {
            format!("Today’s high of {h}° is {}° {} normal.", diff.abs(), if diff > 0.0 { "above" } else { "below" })
        };
        if h >= r_hi {
            line.push_str(" That would tie or break the record!");
        }
    }
    w.set_climate_line(line.into());
    w.set_climate_normal_left(pos(n_lo));
    w.set_climate_normal_width((pos(n_hi) - pos(n_lo)).max(0.01));
    w.set_climate_has_today(f_hi.is_some() && f_lo.is_some());
    if let (Some(h), Some(l)) = (f_hi, f_lo) {
        w.set_climate_today_left(pos(l));
        w.set_climate_today_width((pos(h) - pos(l)).max(0.005));
    }
    let kv = |k: &str, v: f64| KeyValue { key: k.into(), value: format!("{v}{tu}").into() };
    w.set_climate_stats(model(vec![kv("Normal high", n_hi), kv("Normal low", n_lo), kv("Record high", r_hi), kv("Record low", r_lo)]));
    w.set_climate_years(model(vec!["".into(), "".into(), format!("in {}", c.record_high_year).into(), format!("in {}", c.record_low_year).into()] as Vec<SharedString>));
    let precip = if metric { format!("{:.1} mm", c.normal_precip) } else { format!("{:.2} in", c.normal_precip / 25.4) };
    w.set_climate_foot(format!("{} · {} years (1991–{}) · normal precipitation {precip}", now.format("%B %-d"), c.years, now.year() - 1).into());
    w.set_climate_status("ready".into());
}
