//! On-device radar rendering (the native counterpart of SkyView's WebAssembly
//! renderer). Instead of LibreWXR's colored + server-smoothed tiles, the map
//! downloads one *unsmoothed* tile per frame/position in the Black and White
//! scheme with the snow mask on. That scheme gives every (dBZ, rain/snow) pair a
//! unique color, so each pixel decodes back to a LibreWXR color-table row:
//! 0-127 rain, 128-255 snow. From those codes any scheme is colored locally and
//! smoothed exactly like the server does (colorize, then Pillow's GaussianBlur).
//!
//! Compared with server tiles: ~3-5× smaller downloads, quicker server
//! responses, one download serves every color scheme / smoothing / snow setting,
//! and snow keeps its own colors (SkyView's raw-tile renderer can't do that).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};

use crate::radar_colors::{SCHEMES, TABLES};

const BASE_SMOOTH_RADIUS: f32 = 1.0; // LibreWXR settings.smooth_radius default
const DEFAULT_SCHEME: usize = 7; // LibreWXR falls back to Rainbow @ Selex SI
/// The scheme downloaded for on-device rendering (every color unique).
pub const SOURCE_SCHEME: u32 = 0;

/// A decoded tile: one color-table row per pixel (0 = nothing).
pub struct RawTile {
    pub size: usize,
    /// Empty when the whole tile is transparent.
    pub codes: Vec<u8>,
    /// Tile pixels per source radar pixel (0 = too sparse to tell).
    pub block: u8,
}

impl RawTile {
    pub fn bytes(&self) -> usize {
        self.codes.len() + 64
    }
}

/// Color → row of the source scheme, for decoding.
fn code_of() -> &'static HashMap<u32, u8> {
    static MAP: OnceLock<HashMap<u32, u8>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = HashMap::new();
        for (row, c) in TABLES[SOURCE_SCHEME as usize].iter().enumerate() {
            if c & 0xff != 0 {
                m.insert(*c, row as u8);
            }
        }
        m
    })
}

/// Decode a source tile. Errors when it doesn't look like one (unknown colors),
/// so the caller can fall back to a server-rendered tile.
pub fn decode(bytes: &[u8]) -> Result<RawTile, String> {
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::IDENTITY);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    let (w, h) = (info.width as usize, info.height as usize);
    if w != h || w == 0 {
        return Err("not a square tile".into());
    }
    let indexed = info.color_type == png::ColorType::Indexed && info.bit_depth == png::BitDepth::Eight;
    if !indexed {
        return decode_rgba(bytes);
    }
    // Palette index → code. Unknown visible colors mean a different scheme/format.
    let plte = info.palette.clone().ok_or("no palette")?;
    let trns = info.trns.clone();
    let map = code_of();
    let mut lut = [0u8; 256];
    for (i, rgb) in plte.chunks_exact(3).enumerate().take(256) {
        let a = trns.as_ref().and_then(|t| t.get(i).copied()).unwrap_or(255);
        if a == 0 {
            continue;
        }
        let c = u32::from_be_bytes([rgb[0], rgb[1], rgb[2], a]);
        lut[i] = *map.get(&c).ok_or_else(|| format!("unexpected color #{c:08x}"))?;
    }
    let mut buf = vec![0u8; reader.output_buffer_size().ok_or("bad size")?];
    let out = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let mut codes = vec![0u8; w * h];
    let mut any = false;
    for y in 0..h {
        let row = &buf[y * out.line_size..y * out.line_size + w];
        let o = &mut codes[y * w..(y + 1) * w];
        for x in 0..w {
            o[x] = lut[row[x] as usize];
            any |= o[x] != 0;
        }
    }
    Ok(finish(w, codes, any))
}

/// Slow path for non-palette PNGs: map each RGBA pixel's color.
fn decode_rgba(bytes: &[u8]) -> Result<RawTile, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    let w = img.width() as usize;
    let map = code_of();
    let mut any = false;
    let mut codes = Vec::with_capacity(w * w);
    for p in img.pixels() {
        let c = if p.0[3] == 0 { 0 } else { *map.get(&u32::from_be_bytes(p.0)).ok_or("unexpected color")? };
        any |= c != 0;
        codes.push(c);
    }
    Ok(finish(w, codes, any))
}

fn finish(size: usize, codes: Vec<u8>, any: bool) -> RawTile {
    if !any {
        return RawTile { size, codes: vec![], block: 0 };
    }
    let block = estimate_block(&codes, size);
    RawTile { size, codes, block }
}

/// Tiles are nearest-neighbour samples of the source radar grid, so at high zoom
/// each source pixel is a block of identical values. The most common length of an
/// interior run (bounded by different non-zero values) is that block size.
fn estimate_block(v: &[u8], w: usize) -> u8 {
    let mut hist = [0u32; 65];
    let mut total = 0u32;
    for row in v.chunks_exact(w) {
        let mut x = 0;
        while x < w {
            let val = row[x];
            let start = x;
            while x < w && row[x] == val {
                x += 1;
            }
            let len = x - start;
            if val != 0 && start > 0 && x < w && row[start - 1] != 0 && row[x] != 0 && len <= 64 {
                hist[len] += 1;
                total += 1;
            }
        }
    }
    if total < 64 {
        return 0;
    }
    (1..=64).max_by_key(|i| (hist[*i], std::cmp::Reverse(*i))).unwrap_or(1) as u8
}

/// LibreWXR's compute_blur_radius(): a quarter of the source-pixel block size,
/// never below the base radius, capped at tile_size / 32. Sparse tiles reuse the
/// last block size measured at the same zoom.
pub fn blur_radius(block: u8, size: usize, z: i32) -> f32 {
    static BY_ZOOM: Mutex<Vec<(i32, u8)>> = Mutex::new(Vec::new());
    let mut known = BY_ZOOM.lock().unwrap();
    let block = if block > 0 {
        known.retain(|k| k.0 != z);
        known.push((z, block));
        block
    } else {
        known.iter().find(|k| k.0 == z).map(|k| k.1).unwrap_or(1)
    };
    (BASE_SMOOTH_RADIUS * (block as f32 * 0.25).max(1.0)).min(size as f32 / 32.0)
}

/// Code → RGBA (memory order r, g, b, a) for a scheme. Without snow colors, snow
/// rows use the rain color for the same dBZ, as the server does.
pub fn lut(scheme: u32, snow: bool) -> [[u8; 4]; 256] {
    let s = if (scheme as usize) < SCHEMES { scheme as usize } else { DEFAULT_SCHEME };
    let mut out = [[0u8; 4]; 256];
    for (code, o) in out.iter_mut().enumerate().skip(1) {
        let row = if snow { code } else { code & 127 };
        *o = TABLES[s][row].to_be_bytes();
    }
    out
}

/// A neighbour for stitching: loaded, known empty, or not loaded (edge-replicated).
pub enum Near<'a> {
    Codes(&'a [u8]),
    Empty,
    Unknown,
}

/// Colorize + smooth one tile from its 3×3 neighbourhood (row-major, [4] = centre,
/// which must be `Codes`). Returns size² RGBA bytes (straight alpha).
pub fn render(near: &[Near; 9], size: usize, lut: &[[u8; 4]; 256], radius: f32) -> Vec<u8> {
    let pad = if radius >= 0.5 { (radius * 3.0).floor() as usize } else { 0 };
    let pw = size + 2 * pad;
    let Near::Codes(centre) = near[4] else { return vec![0; size * size * 4] };

    // Stitch the padded code grid; an unknown neighbour replicates the centre's edge.
    let mut img: Vec<[u8; 4]> = vec![[0; 4]; pw * pw];
    for py in 0..pw {
        let ty = py as isize - pad as isize;
        let ny = if ty < 0 { 0 } else if ty >= size as isize { 2 } else { 1 };
        let ly = ty.rem_euclid(size as isize) as usize;
        let cy = ty.clamp(0, size as isize - 1) as usize;
        for px in 0..pw {
            let tx = px as isize - pad as isize;
            let nx = if tx < 0 { 0 } else if tx >= size as isize { 2 } else { 1 };
            let code = match near[ny * 3 + nx] {
                Near::Codes(t) => t[ly * size + tx.rem_euclid(size as isize) as usize],
                Near::Empty => 0,
                Near::Unknown => centre[cy * size + tx.clamp(0, size as isize - 1) as usize],
            };
            img[py * pw + px] = lut[code as usize];
        }
    }

    if radius >= 0.5 {
        // Pillow's GaussianBlur: three extended-box passes each way.
        let box_r = extended_box_radius(radius, 3);
        let mut tmp = vec![[0u8; 4]; pw * pw];
        for _ in 0..3 {
            box_blur_rows(&img, &mut tmp, pw, pw, box_r);
            std::mem::swap(&mut img, &mut tmp);
        }
        transpose(&img, &mut tmp, pw);
        std::mem::swap(&mut img, &mut tmp);
        for _ in 0..3 {
            box_blur_rows(&img, &mut tmp, pw, pw, box_r);
            std::mem::swap(&mut img, &mut tmp);
        }
        transpose(&img, &mut tmp, pw);
        std::mem::swap(&mut img, &mut tmp);
    }

    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for p in &img[(y + pad) * pw + pad..(y + pad) * pw + pad + size] {
            out.extend_from_slice(p);
        }
    }
    out
}

/// Pillow's _gaussian_blur_radius(): the extended-box radius whose repeated box
/// blurs approximate a Gaussian of standard deviation `sigma`.
fn extended_box_radius(sigma: f32, passes: i32) -> f32 {
    let sigma2 = sigma * sigma / passes as f32;
    let l_full = (12.0 * sigma2 + 1.0).sqrt();
    let l = ((l_full - 1.0) / 2.0).floor();
    let a = (2.0 * l + 1.0) * (l * (l + 1.0) - 3.0 * sigma2) / (6.0 * (sigma2 - (l + 1.0) * (l + 1.0)));
    l + a
}

/// One extended-box pass along each row (Pillow's ImagingLineBoxBlur32): a window
/// of 2r+1 full-weight pixels plus the two just outside at fractional weight,
/// edges clamped, 24-bit fixed point.
fn box_blur_rows(input: &[[u8; 4]], out: &mut [[u8; 4]], w: usize, h: usize, radius: f32) {
    let r = radius as isize;
    let ww = ((1u64 << 24) as f32 / (radius * 2.0 + 1.0)) as u64;
    let fw = ((1u64 << 24) - (r as u64 * 2 + 1) * ww) / 2;
    let last = w as isize - 1;
    let at = |i: isize| i.clamp(0, last) as usize;
    for y in 0..h {
        let line = &input[y * w..(y + 1) * w];
        let o = &mut out[y * w..(y + 1) * w];
        let mut acc = [0u64; 4];
        for k in -r..=r {
            let p = line[at(k)];
            for c in 0..4 {
                acc[c] += p[c] as u64;
            }
        }
        for x in 0..w as isize {
            let a = line[at(x - r - 1)];
            let b = line[at(x + r + 1)];
            let leaving = line[at(x - r)];
            let px = &mut o[x as usize];
            for c in 0..4 {
                let bulk = acc[c] * ww + (a[c] as u64 + b[c] as u64) * fw;
                px[c] = ((bulk + (1 << 23)) >> 24).min(255) as u8;
                acc[c] = acc[c] + b[c] as u64 - leaving[c] as u64;
            }
        }
    }
}

fn transpose(input: &[[u8; 4]], out: &mut [[u8; 4]], n: usize) {
    // 32×32 blocks keep both sides cache-friendly.
    for by in (0..n).step_by(32) {
        for bx in (0..n).step_by(32) {
            for y in by..(by + 32).min(n) {
                for x in bx..(bx + 32).min(n) {
                    out[x * n + y] = input[y * n + x];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Download a live tile in both forms and compare the on-device render with
    /// the server's: colors should match almost everywhere.
    #[test]
    #[ignore]
    fn matches_server() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let c = crate::http::client();
            let frames = crate::services::radar_frames(&c).await.unwrap();
            let f = frames.iter().rev().find(|f| f.kind == "past").unwrap();
            for (z, x, y) in [(5, 8, 11), (6, 16, 23), (4, 4, 5)] {
                let base = format!("{}{}/512/{z}/{x}/{y}", f.host, f.path);
                let t0 = std::time::Instant::now();
                let src = c.get(format!("{base}/0/0_1.png")).send().await.unwrap().bytes().await.unwrap();
                let t_src = t0.elapsed();
                let t0 = std::time::Instant::now();
                let srv = c.get(format!("{base}/7/0_1.png")).send().await.unwrap().bytes().await.unwrap();
                let t_srv = t0.elapsed();
                let t0 = std::time::Instant::now();
                let raw = decode(&src).expect("decode");
                let t_dec = t0.elapsed();
                let t0 = std::time::Instant::now();
                let mine = if raw.codes.is_empty() {
                    vec![0; 512 * 512 * 4]
                } else {
                    render(&[Near::Unknown, Near::Unknown, Near::Unknown, Near::Unknown, Near::Codes(&raw.codes), Near::Unknown, Near::Unknown, Near::Unknown, Near::Unknown], 512, &lut(7, true), 0.0)
                };
                let t_ren = t0.elapsed();
                let theirs = image::load_from_memory(&srv).unwrap().to_rgba8().into_raw();
                let differ = mine.chunks(4).zip(theirs.chunks(4)).filter(|(a, b)| a != b && !(a[3] == 0 && b[3] == 0)).count();
                let blur_t0 = std::time::Instant::now();
                if !raw.codes.is_empty() {
                    let near = [Near::Unknown, Near::Unknown, Near::Unknown, Near::Unknown, Near::Codes(&raw.codes), Near::Unknown, Near::Unknown, Near::Unknown, Near::Unknown];
                    render(&near, 512, &lut(7, true), blur_radius(raw.block, 512, z));
                }
                println!(
                    "z{z}: source {} KB in {t_src:?}, server {} KB in {t_srv:?}; decode {t_dec:?}, color {t_ren:?}, color+blur {:?}; block {}; pixels differing (unsmoothed): {differ}",
                    src.len() / 1024, srv.len() / 1024, blur_t0.elapsed(), raw.block
                );
                assert!(differ < 512 * 512 / 1000, "on-device colors differ from the server's");
            }
        });
    }
}
