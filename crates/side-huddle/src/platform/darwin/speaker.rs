//! SpeakerWatcher — live speaker detection via CGWindowListCreateImage + AX tree.
//!
//! Polls while a meeting is active: finds the participant tiles through the
//! Accessibility API (name and screen position), captures the window and asks
//! `crate::speaking` which tiles show the speaking ring.  When the set of
//! speakers changes, calls the registered `on_change` closure with the time of
//! the picture where the change was first seen.
//!
//! Runs on its own thread and never touches the audio path: if anything here
//! fails, the recording goes on without names.
//!
//! Set `HUDDLE_SPEAKER_DEBUG=1` to print what is measured on each tile, with
//! no names.

use std::collections::BTreeSet;
use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex};
use core_foundation_sys::base::{CFRelease, CFTypeRef};
use core_foundation_sys::dictionary::{CFDictionaryGetValue, CFDictionaryRef};
use core_foundation_sys::number::{CFNumberGetValue, CFNumberRef, kCFNumberFloat64Type, kCFNumberSInt32Type};
use core_foundation_sys::string::{CFStringGetCString, CFStringRef, kCFStringEncodingUTF8};
use core_graphics::geometry::CGRect;

use crate::meeting_window::{self, Kind};
use crate::speaking::{self, Frame, SpeakerTracker, TileRect};

// ── CoreGraphics raw bindings ─────────────────────────────────────────────────

type CGImageRef      = *mut c_void;
type CGContextRef    = *mut c_void;
type CGColorSpaceRef = *mut c_void;

const KCG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
const KCG_BITMAP_BYTE_ORDER_32_BIG:       u32 = 4 << 12;
const KCG_WINDOW_LIST_INCLUDING_WINDOW:   u32 = 1 << 3;
const KCG_WINDOW_IMAGE_IGNORE_FRAMING:    u32 = 1 << 0;
const KCG_WINDOW_IMAGE_NOMINAL_RES:       u32 = 1 << 4;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    static CGRectNull: CGRect;
    fn CGImageGetWidth(img: CGImageRef)  -> usize;
    fn CGImageGetHeight(img: CGImageRef) -> usize;
    fn CGImageRelease(img: CGImageRef);
    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(cs: CGColorSpaceRef);
    fn CGBitmapContextCreate(data: *mut u8, w: usize, h: usize,
        bpc: usize, bpr: usize, cs: CGColorSpaceRef, info: u32) -> CGContextRef;
    fn CGContextDrawImage(ctx: CGContextRef, rect: CGRect, img: CGImageRef);
    fn CGContextRelease(ctx: CGContextRef);
}

// ── Window capture ────────────────────────────────────────────────────────────

/// CGWindowListCreateImage loaded via dlsym — bypasses the macOS 15+ header
/// "unavailable" annotation while the symbol still ships in CoreGraphics.dylib.
fn capture_window_cg(window_id: u32) -> Option<CGImageRef> {
    type Fn = unsafe extern "C" fn(CGRect, u32, u32, u32) -> CGImageRef;
    let sym = CString::new("CGWindowListCreateImage").unwrap();
    let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, sym.as_ptr()) };
    if ptr.is_null() { return None; }
    let f: Fn = unsafe { std::mem::transmute(ptr) };
    let img = unsafe {
        f(CGRectNull, KCG_WINDOW_LIST_INCLUDING_WINDOW, window_id,
          KCG_WINDOW_IMAGE_IGNORE_FRAMING | KCG_WINDOW_IMAGE_NOMINAL_RES)
    };
    if img.is_null() { None } else { Some(img) }
}

fn cg_image_to_rgba(img: CGImageRef) -> Option<(Vec<u8>, i32, i32)> {
    let w = unsafe { CGImageGetWidth(img) };
    let h = unsafe { CGImageGetHeight(img) };
    if w == 0 || h == 0 { return None; }
    let mut buf = vec![0u8; w * h * 4];
    let cs  = unsafe { CGColorSpaceCreateDeviceRGB() };
    let ctx = unsafe { CGBitmapContextCreate(buf.as_mut_ptr(), w, h, 8, w * 4, cs,
        KCG_IMAGE_ALPHA_PREMULTIPLIED_LAST | KCG_BITMAP_BYTE_ORDER_32_BIG) };
    if ctx.is_null() { unsafe { CGColorSpaceRelease(cs); } return None; }
    let rect = CGRect::new(
        &core_graphics::geometry::CGPoint { x: 0.0, y: 0.0 },
        &core_graphics::geometry::CGSize  { width: w as f64, height: h as f64 },
    );
    unsafe { CGContextDrawImage(ctx, rect, img); CGContextRelease(ctx); CGColorSpaceRelease(cs); }
    Some((buf, w as i32, h as i32))
}

// ── AX tile finder ────────────────────────────────────────────────────────────

struct Tile {
    name:  String,
    /// Speaking state spelled out in the accessibility title, if any.
    state: Option<bool>,
    x: f64, y: f64, w: f64, h: f64,
}

/// Smallest height, in points, of a participant tile.  Rows of an open menu
/// have the same accessibility role and are shorter.
const MIN_TILE_HEIGHT: f64 = 48.0;

fn strip_ax_state_suffixes(s: &str) -> String {
    let cut = [", muted", ", unmuted", ", speaking", ", not speaking", ", Context menu"];
    let mut end = s.len();
    for pat in &cut { if let Some(p) = s.find(pat) { end = end.min(p); } }
    s[..end].trim().to_owned()
}

/// True when macOS lets this app use the Accessibility API.
fn ax_trusted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" { fn AXIsProcessTrusted() -> bool; }
    unsafe { AXIsProcessTrusted() }
}

/// Participant tiles in the windows of process `pid`, and how many elements
/// were visited.
fn ax_find_tiles(pid: i32) -> (Vec<Tile>, usize) {
    type AXUIElementRef = *mut c_void;
    type AXValueRef     = *mut c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(el: AXUIElementRef, attr: CFStringRef,
                                         out: *mut CFTypeRef) -> i32;
        fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef,
                                         val: CFTypeRef) -> i32;
        fn AXValueGetValue(val: AXValueRef, ty: u32, out: *mut c_void) -> bool;
    }
    #[repr(C)] #[derive(Default,Copy,Clone)] struct Pt { x: f64, y: f64 }
    #[repr(C)] #[derive(Default,Copy,Clone)] struct Sz { w: f64, h: f64 }

    unsafe fn ax_str(el: AXUIElementRef, k: &str) -> Option<String> {
        let cf = CFString::new(k);
        let mut v: CFTypeRef = std::ptr::null_mut();
        if AXUIElementCopyAttributeValue(el, cf.as_concrete_TypeRef(), &mut v) != 0 || v.is_null() { return None; }
        let mut buf = vec![0i8; 1024];
        let ok = CFStringGetCString(v as CFStringRef, buf.as_mut_ptr(), 1024, kCFStringEncodingUTF8);
        CFRelease(v);
        if ok != 0 { std::ffi::CStr::from_ptr(buf.as_ptr()).to_str().ok().map(|s| s.to_owned()) } else { None }
    }
    unsafe fn ax_val<T: Default>(el: AXUIElementRef, k: &str, ty: u32) -> Option<T> {
        let cf = CFString::new(k);
        let mut v: CFTypeRef = std::ptr::null_mut();
        if AXUIElementCopyAttributeValue(el, cf.as_concrete_TypeRef(), &mut v) != 0 || v.is_null() { return None; }
        let mut out = T::default();
        let ok = AXValueGetValue(v as AXValueRef, ty, &mut out as *mut T as *mut c_void);
        CFRelease(v);
        if ok { Some(out) } else { None }
    }
    unsafe fn ax_kids(el: AXUIElementRef) -> (core_foundation_sys::array::CFArrayRef, Vec<AXUIElementRef>) {
        let cf = CFString::new("AXChildren");
        let mut v: CFTypeRef = std::ptr::null_mut();
        if AXUIElementCopyAttributeValue(el, cf.as_concrete_TypeRef(), &mut v) != 0 || v.is_null() {
            return (std::ptr::null(), vec![]);
        }
        let arr = v as core_foundation_sys::array::CFArrayRef;
        let kids = (0..CFArrayGetCount(arr)).map(|i| CFArrayGetValueAtIndex(arr, i) as AXUIElementRef).collect();
        (arr, kids)
    }
    unsafe fn find_name_text(el: AXUIElementRef, depth: usize) -> Option<String> {
        if depth > 8 { return None; }
        if ax_str(el, "AXRole").as_deref() == Some("AXStaticText") {
            if let Some(v) = ax_str(el, "AXValue") { if !v.is_empty() { return Some(v); } }
        }
        let (arr, kids) = ax_kids(el);
        let mut r = None;
        for kid in kids { if r.is_none() { r = find_name_text(kid, depth + 1); } }
        if !arr.is_null() { CFRelease(arr as CFTypeRef); }
        r
    }
    unsafe fn recurse(el: AXUIElementRef, depth: usize, out: &mut Vec<Tile>, visited: &mut usize) {
        *visited += 1;
        if depth >= 40 { return; }
        let role = ax_str(el, "AXRole").unwrap_or_default();
        if role == "AXMenuBar" { return; } // the app's own menus
        if role == "AXMenuItem" {
            let raw = ax_str(el, "AXTitle").filter(|s| !s.is_empty())
                .or_else(|| ax_str(el, "AXDescription")).unwrap_or_default();
            let name = find_name_text(el, 0).or_else(|| {
                let n = strip_ax_state_suffixes(&raw);
                if n.is_empty() { None } else { Some(n) }
            }).unwrap_or_default();
            if !name.is_empty() {
                if let (Some(p), Some(s)) = (ax_val::<Pt>(el,"AXPosition",1), ax_val::<Sz>(el,"AXSize",2)) {
                    if s.w >= MIN_TILE_HEIGHT && s.h >= MIN_TILE_HEIGHT {
                        let state = speaking::state_from_title(&raw);
                        out.push(Tile { name, state, x:p.x, y:p.y, w:s.w, h:s.h });
                    }
                }
            }
            return;
        }
        let (arr, kids) = ax_kids(el);
        for kid in kids { recurse(kid, depth+1, out, visited); }
        if !arr.is_null() { CFRelease(arr as CFTypeRef); }
    }

    let (mut tiles, mut visited) = (Vec::new(), 0);
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if !app.is_null() {
            use core_foundation_sys::number::kCFBooleanTrue;
            let attr = CFString::new("AXEnhancedUserInterface");
            AXUIElementSetAttributeValue(app, attr.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef);
            recurse(app, 0, &mut tiles, &mut visited);
            CFRelease(app as CFTypeRef);
        }
    }
    (tiles, visited)
}

// ── Window discovery ──────────────────────────────────────────────────────────

struct MeetingWindow { id: u32, pid: i32, x: f64, y: f64, w: f64, h: f64 }

impl MeetingWindow {
    fn holds(&self, t: &Tile) -> bool {
        let (cx, cy) = (t.x + t.w / 2.0, t.y + t.h / 2.0);
        cx >= self.x && cx < self.x + self.w && cy >= self.y && cy < self.y + self.h
    }
}

/// Windows of `app` where participants can show up, largest first: the meeting
/// itself and the compact view Teams floats while the meeting is out of sight.
/// `crate::meeting_window` tells them from the main window.  When only the
/// main window is recognised, the largest window is returned, in case the
/// meeting is inside it.
fn find_meeting_windows(app: &str) -> Vec<MeetingWindow> {
    use core_graphics::window::{CGWindowListCopyWindowInfo, kCGNullWindowID, kCGWindowListOptionAll};

    let owner = super::window::cg_window_owner(app).to_lowercase();
    let list = unsafe { CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID) };
    if list.is_null() { return vec![]; }
    let n = unsafe { CFArrayGetCount(list as _) };

    let (mut meeting, mut other) = (Vec::new(), Vec::new());
    for i in 0..n {
        let item = unsafe { CFArrayGetValueAtIndex(list as _, i) } as CFDictionaryRef;
        if item.is_null() { continue; }
        // Allow layer 0 (normal) and small positive layers (floating panels / compact overlay)
        if !(0..=3).contains(&cg_i32(item,"kCGWindowLayer")) { continue; }
        if !cg_str(item,"kCGWindowOwnerName").unwrap_or_default().to_lowercase().contains(&owner) { continue; }
        let id = cg_i32(item,"kCGWindowNumber") as u32;
        if id == 0 { continue; }
        let bd_key = CFString::new("kCGWindowBounds");
        let bd = unsafe { CFDictionaryGetValue(item, bd_key.as_concrete_TypeRef() as *const c_void) } as CFDictionaryRef;
        if bd.is_null() { continue; }
        let win = MeetingWindow {
            id, pid: cg_i32(item,"kCGWindowOwnerPID"),
            x: cg_f64(bd,"X"), y: cg_f64(bd,"Y"), w: cg_f64(bd,"Width"), h: cg_f64(bd,"Height"),
        };
        // Low enough for the compact view
        if win.w < 200.0 || win.h < 150.0 { continue; }
        let Some(img) = capture_window_cg(id) else { continue };
        unsafe { CGImageRelease(img); }
        let title = cg_str(item,"kCGWindowName").unwrap_or_default();
        if meeting_window::classify(app, &title) == Kind::NotMeeting { other.push(win) } else { meeting.push(win) }
    }
    unsafe { CFRelease(list as CFTypeRef); }

    let largest_first = |v: &mut Vec<MeetingWindow>| v.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
    if meeting.is_empty() {
        largest_first(&mut other);
        other.truncate(1);
        return other;
    }
    largest_first(&mut meeting);
    meeting
}

fn cg_i32(d: CFDictionaryRef, k: &str) -> i32 {
    let cf = CFString::new(k);
    let v = unsafe { CFDictionaryGetValue(d, cf.as_concrete_TypeRef() as *const c_void) };
    if v.is_null() { return 0; }
    let mut n = 0i32;
    unsafe { CFNumberGetValue(v as CFNumberRef, kCFNumberSInt32Type, &mut n as *mut _ as *mut c_void); }
    n
}
fn cg_f64(d: CFDictionaryRef, k: &str) -> f64 {
    let cf = CFString::new(k);
    let v = unsafe { CFDictionaryGetValue(d, cf.as_concrete_TypeRef() as *const c_void) };
    if v.is_null() { return 0.0; }
    let mut n = 0f64;
    unsafe { CFNumberGetValue(v as CFNumberRef, kCFNumberFloat64Type, &mut n as *mut _ as *mut c_void); }
    n
}
fn cg_str(d: CFDictionaryRef, k: &str) -> Option<String> {
    let cf = CFString::new(k);
    let v = unsafe { CFDictionaryGetValue(d, cf.as_concrete_TypeRef() as *const c_void) };
    if v.is_null() { return None; }
    let mut buf = vec![0i8; 1024];
    let ok = unsafe { CFStringGetCString(v as CFStringRef, buf.as_mut_ptr(), 1024, kCFStringEncodingUTF8) };
    if ok != 0 { unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()).to_str().ok().map(|s| s.to_owned()) } } else { None }
}

// ── One look at the window ────────────────────────────────────────────────────

/// What one look at the meeting windows showed.
struct Observation {
    visible:  BTreeSet<String>,
    speaking: BTreeSet<String>,
}

/// Looks at the visible meeting windows once.  Returns the time the pictures
/// were taken, and `None` when no participant tile could be read.
///
/// Each AX tile is matched to whichever window's screen-bounds contain its
/// centre point, and judged only by its own pixels.
///
/// The tiles are looked up in the process that owns the windows.  The one using
/// the microphone, which is how the meeting was noticed, can be a helper
/// process with no windows at all.
fn observe(app: &str) -> (Instant, Option<Observation>) {
    let debug = std::env::var_os("HUDDLE_SPEAKER_DEBUG").is_some();
    let windows = find_meeting_windows(app);
    let mut pids: Vec<i32> = windows.iter().map(|w| w.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    let (mut tiles, mut visited) = (Vec::new(), 0);
    for pid in pids {
        let (t, v) = ax_find_tiles(pid);
        tiles.extend(t);
        visited += v;
    }
    let at = Instant::now();
    if debug {
        eprintln!("speaker-debug look: accessibility {} windows {} elements {visited} tiles {}",
                  ax_trusted(), windows.len(), tiles.len());
    }
    let mut seen = Observation { visible: BTreeSet::new(), speaking: BTreeSet::new() };

    for (i, win) in windows.iter().enumerate() {
        // The first (largest) window that contains the tile owns it.
        let mine: Vec<&Tile> = tiles.iter()
            .filter(|t| windows.iter().position(|w| w.holds(t)) == Some(i))
            .collect();
        if mine.is_empty() { continue; }

        let Some(img) = capture_window_cg(win.id) else { continue };
        let rgba = cg_image_to_rgba(img);
        unsafe { CGImageRelease(img); }
        let Some((px, w, h)) = rgba else { continue };
        let (sx, sy) = (w as f64 / win.w, h as f64 / win.h);
        let frame = Frame { px: &px, w, h };

        for (n, t) in mine.into_iter().enumerate() {
            let rect = TileRect {
                x: (t.x - win.x) * sx, y: (t.y - win.y) * sy, w: t.w * sx, h: t.h * sy, scale: sx,
            };
            let ring = speaking::ring_in(&frame, &rect);
            let on = t.state.unwrap_or(ring.is_some());
            if debug {
                eprintln!("speaker-debug window {i} {w}x{h} tile {n} {:.0}x{:.0} title {:?} ring {ring:?} \
                           closest {} speaking {on}",
                          rect.w, rect.h, t.state, speaking::describe(&frame, &rect));
            }
            seen.visible.insert(t.name.clone());
            if on { seen.speaking.insert(t.name.clone()); }
        }
    }
    let found = !seen.visible.is_empty();
    (at, found.then_some(seen))
}

// ── SpeakerWatcher ────────────────────────────────────────────────────────────

/// Polls speaker state and calls `on_change(time, speakers)` whenever the set
/// changes.
pub(crate) struct SpeakerWatcher {
    stop_tx: std::sync::mpsc::SyncSender<()>,
    stopped: Arc<AtomicBool>,
}

impl SpeakerWatcher {
    pub(crate) fn start(
        app: String,
        on_change: impl Fn(Instant, Vec<String>) + Send + 'static,
    ) -> Self {
        let (stop_tx, stop_rx) = sync_channel::<()>(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped2 = Arc::clone(&stopped);
        std::thread::spawn(move || {
            let mut tracker = SpeakerTracker::default();
            loop {
                match stop_rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                let (at, seen) = std::panic::catch_unwind(|| observe(&app))
                    .unwrap_or_else(|_| (Instant::now(), None));
                // A look can outlast the meeting; it must not leak into the next.
                if stopped2.load(Ordering::SeqCst) { break; }
                speaking::stats_frame(at, seen.as_ref().map(|o| &o.visible), ax_trusted());
                if let Some((t, speakers)) = tracker.push(at, seen.map(|o| o.speaking)) {
                    on_change(t, speakers);
                }
            }
        });
        SpeakerWatcher { stop_tx, stopped }
    }
}

impl Drop for SpeakerWatcher {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.stop_tx.try_send(());
    }
}
