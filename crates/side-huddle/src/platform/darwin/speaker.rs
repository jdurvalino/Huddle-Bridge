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

fn ax_find_tiles(pid: i32) -> Vec<Tile> {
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
    unsafe fn recurse(el: AXUIElementRef, depth: usize, out: &mut Vec<Tile>) {
        if depth >= 40 { return; }
        if ax_str(el, "AXRole").as_deref() == Some("AXMenuItem") {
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
        for kid in kids { recurse(kid, depth+1, out); }
        if !arr.is_null() { CFRelease(arr as CFTypeRef); }
    }

    let mut tiles = Vec::new();
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if !app.is_null() {
            use core_foundation_sys::number::kCFBooleanTrue;
            let attr = CFString::new("AXEnhancedUserInterface");
            AXUIElementSetAttributeValue(app, attr.as_concrete_TypeRef(), kCFBooleanTrue as CFTypeRef);
            recurse(app, 0, &mut tiles);
            CFRelease(app as CFTypeRef);
        }
    }
    tiles
}

// ── Window discovery ──────────────────────────────────────────────────────────

/// Returns ALL eligible meeting windows for `owner`, sorted largest-first.
///
/// Teams shows two windows during an active call: the main meeting window
/// (large, all participant tiles visible) and a compact "mini" overlay window
/// that floats when the main window is out of focus (small, shows only the
/// current speaker). Both need to be examined so tiles in either window can
/// trigger speaker detection.
fn find_meeting_windows(owner: &str) -> Vec<(u32, f64, f64, f64, f64)> {
    use core_graphics::window::{CGWindowListCopyWindowInfo, kCGNullWindowID, kCGWindowListOptionAll};

    let skip = ["Calendar","Chat","Activity","Calls","OneDrive","Teams NRC",
                "Microsoft Teams\0","Viva","Engage","Copilot"];

    let list = unsafe { CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID) };
    if list.is_null() { return vec![]; }
    let n = unsafe { CFArrayGetCount(list as _) };

    let mut meeting_wins: Vec<(u32,f64,f64,f64,f64)> = Vec::new();
    let mut fallback: Option<(f64,u32,f64,f64,f64,f64)> = None;

    for i in 0..n {
        let item = unsafe { CFArrayGetValueAtIndex(list as _, i) } as CFDictionaryRef;
        if item.is_null() { continue; }
        // Allow layer 0 (normal) and small positive layers (floating panels / compact overlay)
        let layer = cg_i32(item,"kCGWindowLayer");
        if layer < 0 || layer > 3 { continue; }
        let win_owner = cg_str(item,"kCGWindowOwnerName").unwrap_or_default();
        if !win_owner.to_lowercase().contains(&owner.to_lowercase()) { continue; }
        let id = cg_i32(item,"kCGWindowNumber") as u32;
        if id == 0 { continue; }
        let bd_key = CFString::new("kCGWindowBounds");
        let bd_val = unsafe { CFDictionaryGetValue(item, bd_key.as_concrete_TypeRef() as *const c_void) };
        if bd_val.is_null() { continue; }
        let bd = bd_val as CFDictionaryRef;
        let (x,y,w,h) = (cg_f64(bd,"X"),cg_f64(bd,"Y"),cg_f64(bd,"Width"),cg_f64(bd,"Height"));
        // Slightly relaxed height threshold (150) to catch compact overlay windows
        if w < 200.0 || h < 150.0 { continue; }
        let title = cg_str(item,"kCGWindowName").unwrap_or_default();
        let is_meeting = !title.is_empty()
            && !skip.iter().any(|s| title.starts_with(s))
            && title != "Microsoft Teams";
        if let Some(img) = capture_window_cg(id) {
            unsafe { CGImageRelease(img); }
            if is_meeting {
                meeting_wins.push((id,x,y,w,h));  // collect ALL meeting windows
            }
            let area = w*h;
            if fallback.as_ref().map_or(true,|(a,_,_,_,_,_)| area>*a) {
                fallback = Some((area,id,x,y,w,h));
            }
        }
    }
    unsafe { CFRelease(list as CFTypeRef); }

    if !meeting_wins.is_empty() {
        // Sort largest first — main window leads, mini overlay follows
        meeting_wins.sort_by(|a, b|
            (b.3*b.4).partial_cmp(&(a.3*a.4)).unwrap_or(std::cmp::Ordering::Equal));
        meeting_wins
    } else {
        fallback.map(|(_,id,x,y,w,h)| vec![(id,x,y,w,h)]).unwrap_or_default()
    }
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
fn observe(app: &str, pid: u32) -> (Instant, Option<Observation>) {
    let owner = super::window::cg_window_owner(app);
    let windows = find_meeting_windows(&owner);
    if windows.is_empty() { return (Instant::now(), None); }

    let tiles = ax_find_tiles(pid as i32);
    let at = Instant::now();
    let debug = std::env::var_os("HUDDLE_SPEAKER_DEBUG").is_some();
    let mut seen = Observation { visible: BTreeSet::new(), speaking: BTreeSet::new() };

    for (i, &(id, wx, wy, ww, wh)) in windows.iter().enumerate() {
        let holds = |w: &(u32, f64, f64, f64, f64), t: &Tile| {
            let (cx, cy) = (t.x + t.w / 2.0, t.y + t.h / 2.0);
            cx >= w.1 && cx < w.1 + w.3 && cy >= w.2 && cy < w.2 + w.4
        };
        // The first (largest) window that contains the tile owns it.
        let mine: Vec<&Tile> = tiles.iter()
            .filter(|t| windows.iter().position(|w| holds(w, t)) == Some(i))
            .collect();
        if mine.is_empty() { continue; }

        let Some(img) = capture_window_cg(id) else { continue };
        let rgba = cg_image_to_rgba(img);
        unsafe { CGImageRelease(img); }
        let Some((px, w, h)) = rgba else { continue };
        let (sx, sy) = (w as f64 / ww, h as f64 / wh);
        let frame = Frame { px: &px, w, h };

        for (n, t) in mine.into_iter().enumerate() {
            let rect = TileRect {
                x: (t.x - wx) * sx, y: (t.y - wy) * sy, w: t.w * sx, h: t.h * sy, scale: sx,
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
        pid: u32,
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
                let (at, seen) = std::panic::catch_unwind(|| observe(&app, pid))
                    .unwrap_or_else(|_| (Instant::now(), None));
                // A look can outlast the meeting; it must not leak into the next.
                if stopped2.load(Ordering::SeqCst) { break; }
                speaking::stats_frame(at, seen.as_ref().map(|o| &o.visible));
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
