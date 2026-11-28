//! Live lightning from the Blitzortung.org community network (the public
//! WebSocket their own map uses). Data is free for non-commercial use with
//! attribution, which the map shows. Messages are JSON compressed with a small
//! LZW variant; `decode` undoes it. Only connected while the layer is on.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

const HOSTS: [&str; 6] = ["ws1", "ws8", "ws2", "ws5", "ws6", "ws7"];
pub const KEEP_MS: i64 = 15 * 60_000;
const MAX_STRIKES: usize = 8000;

#[derive(Debug, Clone, Copy)]
pub struct Strike {
    pub time: i64, // epoch ms
    pub lat: f64,
    pub lon: f64,
}

static STRIKES: Mutex<Vec<Strike>> = Mutex::new(Vec::new());
static WANTED: AtomicBool = AtomicBool::new(false);
/// Bumped on every start/stop so an old connection loop knows to quit.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Counts new strikes, so the map only redraws when something changed (or aged).
static DIRTY: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Blitzortung's LZW decoding (the inverse of their server-side packer).
fn decode(data: &str) -> String {
    let chars: Vec<char> = data.chars().collect();
    let Some(first) = chars.first() else { return String::new() };
    let mut dict: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    let mut cur = first.to_string();
    let mut prev = cur.clone();
    let mut out = cur.clone();
    let mut code = 256u32;
    for ch in &chars[1..] {
        let c = *ch as u32;
        let entry = if c < 256 { ch.to_string() } else { dict.get(&c).cloned().unwrap_or_else(|| format!("{prev}{cur}")) };
        out.push_str(&entry);
        cur = entry.chars().next().map(String::from).unwrap_or_default();
        dict.insert(code, format!("{prev}{cur}"));
        code += 1;
        prev = entry;
    }
    out
}

/// Strikes from the last 15 minutes, oldest first.
pub fn recent() -> Vec<Strike> {
    let cutoff = now_ms() - KEEP_MS;
    let mut s = STRIKES.lock().unwrap();
    let old = s.iter().take_while(|x| x.time < cutoff).count();
    s.drain(..old);
    s.clone()
}

/// True once per batch of new strikes.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

pub fn start(rt: &tokio::runtime::Handle) {
    if WANTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    rt.spawn(run(gen));
}

pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    GENERATION.fetch_add(1, Ordering::SeqCst);
    STRIKES.lock().unwrap().clear();
}

fn live(gen: u64) -> bool {
    WANTED.load(Ordering::SeqCst) && GENERATION.load(Ordering::SeqCst) == gen
}

async fn run(gen: u64) {
    let mut host = 0usize;
    let mut retry = 0u32;
    while live(gen) {
        let url = format!("wss://{}.blitzortung.org/", HOSTS[host]);
        match tokio_tungstenite::connect_async(url.as_str()).await {
            Ok((mut ws, _)) => {
                retry = 0;
                if ws.send(Message::text(r#"{"a":111}"#)).await.is_ok() {
                    // Poll with a timeout so a stop() is noticed even when the feed is quiet.
                    while live(gen) {
                        match tokio::time::timeout(Duration::from_secs(2), ws.next()).await {
                            Err(_) => continue,
                            Ok(Some(Ok(Message::Text(t)))) => handle(t.as_str()),
                            Ok(Some(Ok(Message::Ping(p)))) => {
                                let _ = ws.send(Message::Pong(p)).await;
                            }
                            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => break,
                            Ok(Some(Ok(_))) => {}
                        }
                    }
                }
                let _ = ws.close(None).await;
            }
            Err(e) => eprintln!("[lightning] {url}: {e}"),
        }
        if !live(gen) {
            break;
        }
        // Next host, backing off up to 30 s.
        host = (host + 1) % HOSTS.len();
        let delay = (1000u64 << retry.min(5)).min(30_000);
        retry += 1;
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
}

fn handle(text: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&decode(text)) else { return };
    let (Some(lat), Some(lon), Some(t)) = (v["lat"].as_f64(), v["lon"].as_f64(), v["time"].as_f64()) else { return };
    // `time` is nanoseconds since the epoch.
    let mut s = STRIKES.lock().unwrap();
    s.push(Strike { time: (t / 1e6).round() as i64, lat, lon });
    if s.len() > MAX_STRIKES {
        let extra = s.len() - MAX_STRIKES;
        s.drain(..extra);
    }
    DIRTY.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn live_feed() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        super::start(rt.handle());
        std::thread::sleep(std::time::Duration::from_secs(12));
        let n = super::recent().len();
        println!("strikes in 12 s: {n}");
        assert!(n > 0);
    }
}
