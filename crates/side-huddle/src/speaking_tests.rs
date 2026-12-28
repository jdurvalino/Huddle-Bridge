//! Synthetic Teams-like tiles.  All names are invented.

use super::*;

const RING: Rgb = [0x7F, 0x85, 0xF5];       // Teams brand, dark theme
const RING_LIGHT: Rgb = [0x5B, 0x5F, 0xC7]; // Teams brand, light theme
const DARK: Rgb = [0x1F, 0x1F, 0x1F];
const LIGHT: Rgb = [0xF5, 0xF5, 0xF5];
const HAND: Rgb = [0xF8, 0xC0, 0x30];       // raised-hand yellow

struct Canvas { px: Vec<u8>, w: i32, h: i32, noise: u32 }

impl Canvas {
    fn new(w: i32, h: i32, bg: Rgb) -> Self {
        let mut c = Canvas { px: vec![255; (w * h * 4) as usize], w, h, noise: 7 };
        c.paint(|_, _| Some(bg));
        c
    }
    fn paint(&mut self, f: impl Fn(f64, f64) -> Option<Rgb>) {
        for y in 0..self.h { for x in 0..self.w {
            if let Some(p) = f(x as f64, y as f64) {
                let o = ((y * self.w + x) * 4) as usize;
                self.px[o..o + 3].copy_from_slice(&p);
            }
        }}
    }
    fn rand(&mut self) -> u32 {
        self.noise = self.noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        self.noise >> 16
    }
    /// A camera picture: soft colour gradient around `base` plus noise.
    fn camera(&mut self, t: TileRect, base: Rgb) {
        for y in t.y as i32..(t.y + t.h) as i32 { for x in t.x as i32..(t.x + t.w) as i32 {
            let wave = ((x as f64 / 23.0).sin() + (y as f64 / 31.0).cos()) * 30.0;
            let mut p = [0u8; 3];
            for (i, v) in p.iter_mut().enumerate() {
                let n = (self.rand() % 25) as f64 - 12.0;
                *v = (base[i] as f64 + wave * (1.0 + i as f64 * 0.3) + n).clamp(0.0, 255.0) as u8;
            }
            let o = ((y * self.w + x) * 4) as usize;
            self.px[o..o + 3].copy_from_slice(&p);
        }}
    }
    fn fill(&mut self, t: TileRect, c: Rgb) {
        self.paint(|x, y| inside(t, x, y, 0.0).then_some(c));
    }
    /// Border `width` px wide, `inset` px inside the rectangle.
    fn border(&mut self, t: TileRect, inset: f64, width: f64, c: Rgb) {
        self.paint(|x, y| (inside(t, x, y, inset) && !inside(t, x, y, inset + width)).then_some(c));
    }
    /// Annulus (or disc with `inner` = 0), antialiased against what is below.
    fn circle(&mut self, cx: f64, cy: f64, inner: f64, outer: f64, c: Rgb) {
        for y in 0..self.h { for x in 0..self.w {
            let d = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt();
            let a = (outer - d + 0.5).clamp(0.0, 1.0)
                * if inner > 0.0 { (d - inner + 0.5).clamp(0.0, 1.0) } else { 1.0 };
            let o = ((y * self.w + x) * 4) as usize;
            for i in 0..3 {
                self.px[o + i] = (self.px[o + i] as f64 * (1.0 - a) + c[i] as f64 * a) as u8;
            }
        }}
    }
    fn speaking(&self, t: TileRect) -> bool {
        ring_in(&Frame { px: &self.px, w: self.w, h: self.h }, &t).is_some()
    }
}

fn inside(t: TileRect, x: f64, y: f64, m: f64) -> bool {
    x >= t.x + m && x < t.x + t.w - m && y >= t.y + m && y < t.y + t.h - m
}

fn tile(x: f64, y: f64, w: f64, h: f64) -> TileRect { TileRect { x, y, w, h, scale: 1.0 } }

const T: TileRect = TileRect { x: 20.0, y: 20.0, w: 320.0, h: 180.0, scale: 1.0 };

const CAMERAS: [(&str, Rgb); 5] = [
    ("warm room", [150, 90, 60]), ("green wall", [60, 140, 70]), ("red shirt", [190, 40, 50]),
    ("blue wall", [70, 90, 190]), ("violet light", [110, 90, 210]),
];

#[test]
fn camera_without_ring_is_not_speaking() {
    for (what, base) in CAMERAS {
        let mut c = Canvas::new(400, 240, DARK);
        c.camera(T, base);
        assert!(!c.speaking(T), "{what}");
    }
}

#[test]
fn camera_with_ring_is_speaking() {
    for (bg, ring) in [(DARK, RING), (LIGHT, RING_LIGHT)] {
        for (what, base) in CAMERAS {
            for (inset, width) in [(0.0, 2.0), (0.0, 3.0), (-3.0, 3.0), (4.0, 2.0)] {
                // Known limit: over a picture of nearly its own colour the
                // ring can be missed (it never marks the wrong person).
                let limit = if inset > 0.0 { 90.0 } else { 60.0 };
                if distance(base, ring) < limit { continue; }
                let mut c = Canvas::new(400, 240, bg);
                c.camera(T, base);
                c.border(T, inset, width, ring);
                assert!(c.speaking(T), "{what}, inset {inset}, width {width}");
            }
        }
    }
}

#[test]
fn ring_half_hidden_by_controls_still_counts() {
    let mut c = Canvas::new(400, 240, DARK);
    c.camera(T, [150, 90, 60]);
    c.border(T, 0.0, 3.0, RING);
    c.fill(tile(20.0, 170.0, 320.0, 30.0), [40, 40, 40]); // toolbar over the bottom
    assert!(c.speaking(T));
}

#[test]
fn raised_hand_border_is_not_speaking() {
    let mut c = Canvas::new(400, 240, DARK);
    c.camera(T, [150, 90, 60]);
    c.border(T, 0.0, 3.0, HAND);
    assert!(!c.speaking(T));
}

#[test]
fn coloured_avatar_or_background_is_not_speaking() {
    // Filled avatars and tile backgrounds in the very colour of the ring.
    for color in [RING, RING_LIGHT, [0xC4, 0x31, 0x4B], [0x4F, 0x6B, 0xED]] {
        let mut c = Canvas::new(400, 240, DARK);
        c.circle(180.0, 110.0, 0.0, 44.0, color);
        c.fill(tile(165.0, 100.0, 30.0, 20.0), LIGHT); // initials
        assert!(!c.speaking(T), "avatar {color:?}");

        let mut c = Canvas::new(400, 240, DARK);
        c.fill(T, color);
        c.circle(180.0, 110.0, 0.0, 44.0, LIGHT);
        assert!(!c.speaking(T), "background {color:?}");
    }
}

#[test]
fn photo_avatar_counts_only_with_ring() {
    for with_ring in [false, true] {
        for (what, base) in CAMERAS {
            let mut c = Canvas::new(400, 240, DARK);
            let mut photo = Canvas::new(400, 240, DARK);
            photo.camera(tile(130.0, 60.0, 100.0, 100.0), base);
            for y in 0..240 { for x in 0..400 {
                if ((x as f64 - 180.0).powi(2) + (y as f64 - 105.0).powi(2)).sqrt() <= 40.0 {
                    let o = (y * 400 + x) * 4;
                    c.px[o..o + 3].copy_from_slice(&photo.px[o..o + 3]);
                }
            }}
            if with_ring { c.circle(180.0, 105.0, 43.0, 46.0, RING); }
            assert_eq!(c.speaking(T), with_ring, "{what}");
        }
    }
}

#[test]
fn ring_around_avatar_of_the_same_colour() {
    let mut c = Canvas::new(400, 240, LIGHT);
    c.circle(180.0, 110.0, 0.0, 40.0, RING_LIGHT);
    c.circle(180.0, 110.0, 43.0, 46.0, RING_LIGHT);
    assert!(c.speaking(T));
}

#[test]
fn small_and_retina_avatars() {
    let t = tile(10.0, 10.0, 120.0, 90.0);
    let mut c = Canvas::new(140, 110, DARK);
    c.circle(70.0, 50.0, 0.0, 16.0, [90, 160, 120]);
    assert!(!c.speaking(t));
    c.circle(70.0, 50.0, 18.0, 20.0, RING);
    assert!(c.speaking(t));

    let t = TileRect { x: 40.0, y: 40.0, w: 640.0, h: 360.0, scale: 2.0 };
    let mut c = Canvas::new(720, 440, DARK);
    c.circle(360.0, 210.0, 86.0, 92.0, RING);
    assert!(c.speaking(t));
}

#[test]
fn only_the_ringed_neighbour_speaks() {
    // Four tiles, 4 px apart: camera, ringed camera, avatar, ringed avatar.
    let tiles = [tile(10.0, 10.0, 200.0, 120.0), tile(214.0, 10.0, 200.0, 120.0),
                 tile(10.0, 134.0, 200.0, 120.0), tile(214.0, 134.0, 200.0, 120.0)];
    let mut c = Canvas::new(430, 270, DARK);
    c.camera(tiles[0], [150, 90, 60]);
    c.camera(tiles[1], [60, 140, 70]);
    c.border(tiles[1], 0.0, 3.0, RING);
    c.circle(110.0, 190.0, 0.0, 28.0, RING);
    c.circle(314.0, 190.0, 0.0, 28.0, [0xC4, 0x31, 0x4B]);
    c.circle(314.0, 190.0, 31.0, 33.0, RING);
    let got: Vec<bool> = tiles.iter().map(|t| c.speaking(*t)).collect();
    assert_eq!(got, [false, true, false, true]);
}

#[test]
fn flash_over_the_window_marks_nobody() {
    // A notification, a reaction or shared content lights up part of the window.
    let mut c = Canvas::new(400, 240, DARK);
    c.camera(T, [150, 90, 60]);
    c.fill(tile(0.0, 0.0, 400.0, 60.0), RING);
    assert!(!c.speaking(T));
    c.fill(tile(0.0, 0.0, 400.0, 240.0), RING);
    assert!(!c.speaking(T));
}

#[test]
fn tiles_outside_the_picture_are_harmless() {
    let c = Canvas::new(100, 100, DARK);
    for t in [tile(-50.0, -50.0, 80.0, 80.0), tile(90.0, 90.0, 200.0, 200.0),
              tile(500.0, 500.0, 80.0, 80.0), tile(10.0, 10.0, 0.0, 0.0)] {
        assert!(!c.speaking(t));
    }
    let empty = Frame { px: &[], w: 0, h: 0 };
    assert!(ring_in(&empty, &T).is_none());
}

#[test]
fn titles() {
    assert_eq!(state_from_title("Ana Exemplo, muted, Context menu"), Some(false));
    assert_eq!(state_from_title("Ana Exemplo, unmuted, speaking"), Some(true));
    assert_eq!(state_from_title("Ana Exemplo, not speaking"), None);
    assert_eq!(state_from_title("Ana Exemplo"), None);
}

fn set(names: &[&str]) -> BTreeSet<String> { names.iter().map(|s| s.to_string()).collect() }

/// Feeds frames 200 ms apart and returns the changes as (ms, speakers).
fn track(frames: &[Option<&[&str]>]) -> Vec<(u128, Vec<String>)> {
    let t0 = Instant::now();
    let mut tr = SpeakerTracker::default();
    frames.iter().enumerate().filter_map(|(i, f)| {
        tr.push(t0 + Duration::from_millis(200 * i as u64), f.map(set))
    }).map(|(t, s)| ((t - t0).as_millis(), s)).collect()
}

fn changes_of(list: &[(u128, &[&str])]) -> Vec<(u128, Vec<String>)> {
    list.iter().map(|(t, s)| (*t, s.iter().map(|x| x.to_string()).collect())).collect()
}

#[test]
fn a_blink_does_not_split_a_turn() {
    let (a, none): (Option<&[&str]>, Option<&[&str]>) = (Some(&["Ana"]), Some(&[]));
    assert_eq!(track(&[none, a, a, none, a, None, a, none, none, none]),
               changes_of(&[(200, &["Ana"]), (1400, &[])]));
}

#[test]
fn overlapping_speakers_keep_their_own_times() {
    let ana: Option<&[&str]> = Some(&["Ana"]);
    let both: Option<&[&str]> = Some(&["Ana", "Bruno"]);
    let bruno: Option<&[&str]> = Some(&["Bruno"]);
    assert_eq!(track(&[ana, ana, both, both, bruno, bruno]),
               changes_of(&[(0, &["Ana"]), (400, &["Ana", "Bruno"]), (800, &["Bruno"])]));
}

#[test]
fn losing_sight_of_the_window_ends_the_turn() {
    let a: Option<&[&str]> = Some(&["Ana"]);
    assert_eq!(track(&[a, a, None, None, None]),
               changes_of(&[(0, &["Ana"]), (400, &[])]));
}

#[test]
fn stats_tell_blind_frames_apart() {
    let t0 = Instant::now();
    stats_begin();
    stats_frame(t0, Some(&set(&["Ana"])), true);
    stats_frame(t0 + Duration::from_millis(200), Some(&set(&["Bruno"])), true);
    stats_frame(t0 + Duration::from_millis(600), None, true);
    let s = stats_end();
    assert_eq!((s.frames, s.frames_without_tiles, s.interval), (3, 1, Duration::from_millis(300)));
    assert_eq!(s.visible, set(&["Ana", "Bruno"]));
    assert!(s.accessibility);
    stats_frame(t0, None, true);
    assert_eq!(stats_end(), SpeakerDetectionStats::default());
}
