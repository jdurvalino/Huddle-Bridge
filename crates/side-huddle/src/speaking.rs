//! Decides who is speaking from pictures of the participant tiles.
//!
//! Pure logic, with no system calls: the macOS side captures the window and
//! finds the tiles, this module looks at the pixels.  That keeps the rules
//! testable with synthetic images on any platform.
//!
//! Teams marks a speaker with a thin blue-violet ring: around the tile when
//! the camera is on, around the avatar when it is off.  Colour alone says
//! nothing (cameras, photos and coloured avatars are full of it), so a tile
//! only counts when the coloured pixels form that ring: right hue, one single
//! colour, at a constant distance from the tile edge or centre, all the way
//! round, and thin.
//!
//! The hue range and the coverage limits below are estimates based on the
//! Teams brand colours; they were not measured on real meetings.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ── Limits ────────────────────────────────────────────────────────────────────

/// Accepted hue in degrees.  Teams brand colours are around 237°; the yellow
/// "raised hand" border (about 45°) stays out.
const HUE: std::ops::RangeInclusive<f64> = 205.0..=290.0;
/// Largest RGB distance between two pixels of the same ring.
const SAME_COLOR: f64 = 48.0;
/// Smallest RGB distance between the ring and what is next to it.
const CONTRAST: f64 = 40.0;
/// Within this many points of the ring the picture must change, else it is a
/// filled area and not a ring.
const MAX_THICKNESS: f64 = 8.0;
/// Where the ring may sit relative to the tile rectangle (negative = outside).
const EDGE_DEPTH: std::ops::RangeInclusive<f64> = -4.0..=12.0;
/// Share of a side that must show the ring.
const EDGE_COVERAGE: f64 = 0.7;
/// Sides that must show it (a control can cover the fourth).
const EDGE_SIDES: usize = 3;
/// Share of the circle that must show the ring.
const CIRCLE_COVERAGE: f64 = 0.75;

// ── Pixels ────────────────────────────────────────────────────────────────────

type Rgb = [u8; 3];

/// An RGBA picture, top row first.
pub(crate) struct Frame<'a> {
    pub(crate) px: &'a [u8],
    pub(crate) w:  i32,
    pub(crate) h:  i32,
}

impl Frame<'_> {
    fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { return None; }
        let o = (y as usize * self.w as usize + x as usize) * 4;
        self.px.get(o..o + 3).map(|p| [p[0], p[1], p[2]])
    }
}

/// Tile rectangle in pixels of the picture; `scale` is pixels per point.
#[derive(Clone, Copy)]
pub(crate) struct TileRect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) scale: f64,
}

fn distance(a: Rgb, b: Rgb) -> f64 {
    (0..3).map(|i| (a[i] as f64 - b[i] as f64).powi(2)).sum::<f64>().sqrt()
}

fn chroma(p: Rgb) -> i32 {
    let (hi, lo) = (p.iter().max().unwrap(), p.iter().min().unwrap());
    *hi as i32 - *lo as i32
}

fn hue(p: Rgb) -> f64 {
    let c = chroma(p) as f64;
    if c == 0.0 { return 0.0; }
    let [r, g, b] = p.map(|v| v as f64);
    let h = if r >= g && r >= b { ((g - b) / c).rem_euclid(6.0) }
            else if g >= b      { (b - r) / c + 2.0 }
            else                { (r - g) / c + 4.0 };
    h * 60.0
}

fn ring_colored(p: Rgb) -> bool {
    chroma(p) > 35 && HUE.contains(&hue(p))
}

fn median(colors: &[Rgb]) -> Rgb {
    let mut out = [0u8; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut v: Vec<u8> = colors.iter().map(|c| c[i]).collect();
        v.sort_unstable();
        *slot = v[v.len() / 2];
    }
    out
}

/// Share of `expected` probes whose pixel belongs to one single ring colour.
fn coverage(hits: &[Rgb], expected: usize) -> (f64, Rgb) {
    if hits.is_empty() || expected == 0 { return (0.0, [0; 3]); }
    let color = median(hits);
    let same = hits.iter().filter(|&&c| distance(c, color) <= SAME_COLOR).count();
    (same as f64 / expected as f64, color)
}

/// True when the picture changes within the ring thickness, walking from
/// (x, y) in the direction (dx, dy).
fn changes(img: &Frame, p: Rgb, x: f64, y: f64, dx: f64, dy: f64, scale: f64) -> bool {
    let steps = (MAX_THICKNESS * scale).ceil() as i32;
    (1..=steps).any(|i| {
        img.get((x + dx * i as f64).round() as i32, (y + dy * i as f64).round() as i32)
            .is_some_and(|q| distance(p, q) > CONTRAST)
    })
}

/// True when `p` is only the soft edge between its two neighbours along
/// (dx, dy).  The rim of a filled violet avatar fades like that, and would
/// otherwise pass for a thin ring.
fn soft_edge(img: &Frame, p: Rgb, x: f64, y: f64, dx: f64, dy: f64) -> bool {
    (1..=2).any(|i| {
        let near = |k: f64| img.get((x + dx * k).round() as i32, (y + dy * k).round() as i32);
        let (Some(a), Some(b)) = (near(i as f64), near(-i as f64)) else { return false };
        let span = distance(a, b);
        if span < CONTRAST { return false; }
        let along = (0..3)
            .map(|c| (p[c] as f64 - a[c] as f64) * (b[c] as f64 - a[c] as f64))
            .sum::<f64>() / (span * span);
        let on_line: Rgb = std::array::from_fn(|c|
            (a[c] as f64 + along * (b[c] as f64 - a[c] as f64)).clamp(0.0, 255.0) as u8);
        (0.1..=0.9).contains(&along) && distance(p, on_line) < 12.0
    })
}

// ── Ring detection ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ring { Tile, Avatar }

/// The speaking ring shown on this tile, if any.
pub(crate) fn ring_in(img: &Frame, tile: &TileRect) -> Option<Ring> {
    if edge_ring(img, tile) { return Some(Ring::Tile); }
    if avatar_ring(img, tile) { return Some(Ring::Avatar); }
    None
}

/// Numbers behind the decision, to adjust the limits: for each side (top,
/// bottom, left, right) the most complete coloured line of any hue, then the
/// coloured lines crossed on the way from the tile centre upwards.
pub(crate) fn describe(img: &Frame, t: &TileRect) -> String {
    let coloured = |p: Rgb| chroma(p) > 35;
    let hex = |[r, g, b]: Rgb| format!("#{r:02X}{g:02X}{b:02X}");
    let sides = edges(img, t, coloured)
        .map(|(c, color)| format!("{c:.2}/{}", hex(color)))
        .join(" ");
    let cx = t.x + t.w / 2.0;
    let mid = t.y + t.h / 2.0;
    let mut lines = Vec::new();
    for d in 0..(t.h / 2.0) as i32 {
        let y = mid - d as f64;
        let Some(p) = img.get(cx.round() as i32, y as i32) else { break };
        if coloured(p) && changes(img, p, cx, y, 0.0, -1.0, t.scale)
            && changes(img, p, cx, y, 0.0, 1.0, t.scale) {
            lines.push(format!("{d}:{}", hex(p)));
        }
    }
    lines.truncate(8);
    format!("sides [{sides}] axis [{}]", lines.join(" "))
}

/// Ring along the edge of the tile (camera on).
fn edge_ring(img: &Frame, t: &TileRect) -> bool {
    if t.w < 40.0 * t.scale || t.h < 40.0 * t.scale { return false; }
    let good: Vec<Rgb> = edges(img, t, ring_colored).iter()
        .filter(|(c, _)| *c >= EDGE_COVERAGE)
        .map(|(_, color)| *color)
        .collect();
    good.iter().any(|&a|
        good.iter().filter(|&&b| distance(a, b) <= SAME_COLOR).count() >= EDGE_SIDES)
}

/// Best ring line along each side: top, bottom, left, right.
fn edges(img: &Frame, t: &TileRect, accept: fn(Rgb) -> bool) -> [(f64, Rgb); 4] {
    [
        best_edge(img, t, accept, t.x,           t.y,           1.0, 0.0,  0.0,  1.0, t.w),
        best_edge(img, t, accept, t.x,           t.y + t.h - 1.0, 1.0, 0.0,  0.0, -1.0, t.w),
        best_edge(img, t, accept, t.x,           t.y,           0.0, 1.0,  1.0,  0.0, t.h),
        best_edge(img, t, accept, t.x + t.w - 1.0, t.y,           0.0, 1.0, -1.0,  0.0, t.h),
    ]
}

/// Best straight line of ring pixels parallel to one side.  (ox, oy) is the
/// start of the side, (ax, ay) runs along it and (nx, ny) points inwards.
#[allow(clippy::too_many_arguments)]
fn best_edge(img: &Frame, t: &TileRect, accept: fn(Rgb) -> bool, ox: f64, oy: f64, ax: f64, ay: f64,
             nx: f64, ny: f64, len: f64) -> (f64, Rgb) {
    const PROBES: usize = 48;
    let first = (EDGE_DEPTH.start() * t.scale).floor() as i32;
    let last  = (EDGE_DEPTH.end()   * t.scale).ceil() as i32;
    let mut best = (0.0, [0; 3]);
    let mut hits = Vec::with_capacity(PROBES);
    for depth in first..=last {
        hits.clear();
        for i in 0..PROBES {
            // Skip the rounded corners.
            let along = len * (0.12 + 0.76 * (i as f64 + 0.5) / PROBES as f64);
            let x = ox + ax * along + nx * depth as f64;
            let y = oy + ay * along + ny * depth as f64;
            if let Some(p) = img.get(x.round() as i32, y.round() as i32) {
                if accept(p)
                    && !soft_edge(img, p, x, y, nx, ny)
                    && changes(img, p, x, y, nx, ny, t.scale) { hits.push(p); }
            }
        }
        let c = coverage(&hits, PROBES);
        if c.0 > best.0 { best = c; }
    }
    best
}

/// Ring around the avatar in the middle of the tile (camera off).
fn avatar_ring(img: &Frame, t: &TileRect) -> bool {
    let s = t.scale;
    let (cx, cy) = (t.x + t.w / 2.0, t.y + t.h / 2.0);
    // Ring candidates on the vertical axis of the tile.
    let crossings: Vec<f64> = (t.y.max(0.0) as i32..=(t.y + t.h) as i32)
        .map(f64::from)
        .filter(|&y| img.get(cx.round() as i32, y as i32).is_some_and(|p|
            ring_colored(p)
                && changes(img, p, cx, y, 0.0, -1.0, s)
                && changes(img, p, cx, y, 0.0, 1.0, s)))
        .collect();
    // A picture full of thin violet detail is a camera, not an avatar.
    if crossings.len() > 80 { return false; }

    for (i, &top) in crossings.iter().enumerate() {
        for &bottom in &crossings[i + 1..] {
            let (r, mid) = ((bottom - top) / 2.0, (bottom + top) / 2.0);
            if r < 12.0 * s || r > t.w.min(t.h) / 2.0 { continue; }
            if (mid - cy).abs() > t.h * 0.22 { continue; }
            let reach = (3.0 * s).ceil() as i32;
            if (-reach..=reach).any(|dx| is_circle(img, cx + dx as f64, mid, r, s)) {
                return true;
            }
        }
    }
    false
}

fn is_circle(img: &Frame, cx: f64, cy: f64, r: f64, scale: f64) -> bool {
    const PROBES: usize = 64;
    let allowed_misses = (PROBES as f64 * (1.0 - CIRCLE_COVERAGE)) as usize;
    let mut hits = Vec::with_capacity(PROBES);
    for i in 0..PROBES {
        let (dy, dx) = (std::f64::consts::TAU * i as f64 / PROBES as f64).sin_cos();
        let hit = [0.0, -1.0, 1.0].iter().filter_map(|off| {
            let (x, y) = (cx + dx * (r + off), cy + dy * (r + off));
            let p = img.get(x.round() as i32, y.round() as i32)?;
            (ring_colored(p)
                && !soft_edge(img, p, x, y, dx, dy)
                && changes(img, p, x, y, dx, dy, scale)
                && changes(img, p, x, y, -dx, -dy, scale)).then_some(p)
        }).max_by_key(|&p| chroma(p));
        match hit {
            Some(p) => hits.push(p),
            None if i + 1 - hits.len() > allowed_misses => return false,
            None => {}
        }
    }
    coverage(&hits, PROBES).0 >= CIRCLE_COVERAGE
}

// ── State spelled out by the app ──────────────────────────────────────────────

/// Reads the state Teams appends to a tile's accessibility title, when it is
/// there: `Some(false)` for a muted microphone, `Some(true)` for "speaking",
/// `None` when the title says nothing (e.g. Teams in another language).
pub(crate) fn state_from_title(title: &str) -> Option<bool> {
    if title.contains(", muted") { return Some(false); }
    if title.contains(", speaking") { return Some(true); }
    None
}

// ── From frames to changes ────────────────────────────────────────────────────

/// A gap this long is a pause, not a blink of the ring.
const MAX_BLINK: Duration = Duration::from_millis(1000);

/// Turns one observation per frame into "the set of speakers changed at t".
///
/// Frames are held until the next one arrives, so a ring that vanishes for a
/// single frame does not split a turn.  Changes keep the time of the frame
/// where they were first seen.
#[derive(Default)]
pub(crate) struct SpeakerTracker {
    pending: Option<(Instant, BTreeSet<String>)>,
    before:  Option<Instant>,
    current: BTreeSet<String>,
}

impl SpeakerTracker {
    /// `seen` is `None` when the tiles could not be read in this frame.
    pub(crate) fn push(&mut self, at: Instant, seen: Option<BTreeSet<String>>)
        -> Option<(Instant, Vec<String>)>
    {
        let seen = seen.unwrap_or_default();
        let (t, mut held) = match self.pending.replace((at, seen.clone())) {
            Some(p) => p,
            None => return None,
        };
        if self.before.is_some_and(|b| at.saturating_duration_since(b) <= MAX_BLINK) {
            held.extend(self.current.intersection(&seen).cloned());
        }
        self.before = Some(t);
        if held == self.current { return None; }
        self.current = held;
        Some((t, self.current.iter().cloned().collect()))
    }
}

// ── What the detector managed to see ──────────────────────────────────────────

/// How the detector did during a recording, so that an empty timeline can be
/// told apart from "nobody spoke".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpeakerDetectionStats {
    /// Times the meeting window was examined.  0 = detection was off.
    pub frames: u32,
    /// Of those, times no participant tile could be read (window hidden,
    /// Accessibility not granted, unsupported app).
    pub frames_without_tiles: u32,
    /// macOS let the app use the Accessibility API in the last look.  Without
    /// it no tile can be read.
    pub accessibility: bool,
    /// Average time between two examinations.
    pub interval: Duration,
    /// Names on the participant tiles, whether they spoke or not.
    pub visible: BTreeSet<String>,
}

#[derive(Default)]
struct Collector {
    stats: SpeakerDetectionStats,
    span:  Option<(Instant, Instant)>,
}

static COLLECTOR: Mutex<Option<Collector>> = Mutex::new(None);

/// Start counting for a new recording.
pub(crate) fn stats_begin() {
    *COLLECTOR.lock().unwrap() = Some(Collector::default());
}

/// `names` is `None` when no tile could be read.
pub(crate) fn stats_frame(at: Instant, names: Option<&BTreeSet<String>>, accessibility: bool) {
    let mut guard = COLLECTOR.lock().unwrap();
    let Some(c) = guard.as_mut() else { return };
    c.stats.frames += 1;
    c.stats.accessibility = accessibility;
    match names {
        Some(n) => c.stats.visible.extend(n.iter().cloned()),
        None    => c.stats.frames_without_tiles += 1,
    }
    c.span = Some((c.span.map_or(at, |s| s.0), at));
}

/// Stop counting and return the totals.
pub(crate) fn stats_end() -> SpeakerDetectionStats {
    let Some(mut c) = COLLECTOR.lock().unwrap().take() else { return Default::default() };
    if let (Some((a, b)), true) = (c.span, c.stats.frames > 1) {
        c.stats.interval = (b - a) / (c.stats.frames - 1);
    }
    c.stats
}

#[cfg(test)]
#[path = "speaking_tests.rs"]
mod tests;
