// Slide-in overlay — ported from ~/workspace/ms/loom
// NSPanel + WKWebView; no UNUserNotificationCenter; works with or without a bundle.

#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>

extern void shOverlayAction(const char *action);

// ── Delegate ──────────────────────────────────────────────────────────────

@interface _SHOverlayDelegate : NSObject <WKScriptMessageHandler>
@end

static void overlay_fit_height(CGFloat h);
static void overlay_begin_drag(void);

@implementation _SHOverlayDelegate
- (void)userContentController:(WKUserContentController *)ucc
      didReceiveScriptMessage:(WKScriptMessage *)msg {
    NSString *action = [msg.body isKindOfClass:[NSString class]] ? (NSString *)msg.body : @"";
    // Window-chrome messages are handled here and never reach Go.
    if ([action hasPrefix:@"size:"]) {
        overlay_fit_height([[action substringFromIndex:5] doubleValue]);
        return;
    }
    if ([action isEqualToString:@"drag"]) {
        overlay_begin_drag();
        return;
    }
    shOverlayAction(action.UTF8String);
}
@end

// ── Module state ──────────────────────────────────────────────────────────

static NSPanel            *_gOverlay = nil;
static WKWebView          *_gWebView = nil;
static _SHOverlayDelegate *_gODel    = nil;

// ── HTML ──────────────────────────────────────────────────────────────────

static NSString *overlayHTML = @"<!DOCTYPE html>"
"<html><head><meta charset='utf-8'><style>"
"*{margin:0;padding:0;box-sizing:border-box}"
"html,body{background:transparent;width:100%;height:100%;overflow:hidden;"
"font-family:-apple-system,BlinkMacSystemFont,'SF Pro Text',sans-serif;"
"-webkit-font-smoothing:antialiased}"
"#card{position:absolute;top:6px;right:6px;left:6px;cursor:grab;"
"background:rgba(28,28,30,0.93);"
"backdrop-filter:blur(24px) saturate(180%);"
"-webkit-backdrop-filter:blur(24px) saturate(180%);"
"border-radius:14px;border:0.5px solid rgba(255,255,255,0.1);"
"box-shadow:0 2px 6px rgba(0,0,0,0.4);"
"padding:13px 15px;"
"transform:translateX(120%) scale(0.95);opacity:0;"
"transition:transform 0.3s cubic-bezier(0.34,1.56,0.64,1),opacity 0.25s ease}"
"#card.on{transform:translateX(0) scale(1);opacity:1}"
".row{display:flex;align-items:center;gap:9px}"
".dot{width:8px;height:8px;border-radius:50%;flex-shrink:0}"
".green{background:#30d158}.red{background:#ff453a;animation:p 1.2s ease-in-out infinite}"
".yellow{background:#ffd60a}.blue{background:#0a84ff}"
"@keyframes p{0%,100%{opacity:1;transform:scale(1)}50%{opacity:0.55;transform:scale(0.8)}}"
".txt{flex:1;min-width:0}"
".t{color:rgba(255,255,255,0.95);font-size:13px;font-weight:600;line-height:1.3;"
"white-space:nowrap;overflow:hidden;text-overflow:ellipsis}"
".s{color:rgba(255,255,255,0.42);font-size:11px;margin-top:2px}"
".timer{font-variant-numeric:tabular-nums;color:rgba(255,255,255,0.45);font-size:12px;font-weight:500}"
".btns{display:flex;gap:6px;margin-top:10px}"
"button{flex:1;padding:6px 10px;border-radius:8px;font-size:12px;font-weight:500;"
"cursor:pointer;border:none;font-family:inherit;transition:opacity 0.1s}"
"button:active{opacity:0.7}"
".p{background:rgba(10,132,255,0.9);color:#fff}"
".sec{background:rgba(255,255,255,0.1);color:rgba(255,255,255,0.72)}"
"</style></head><body>"
"<div id='card'>"
"<div class='row'>"
"<div class='dot' id='dot'></div>"
"<div class='txt'><div class='t' id='ti'></div><div class='s' id='su'></div></div>"
"<div class='timer' id='tm'></div>"
"<button onclick=\"s('dismiss')\" style='flex:none;background:rgba(255,255,255,0.08);border:none;"
"border-radius:50%;width:20px;height:20px;color:rgba(255,255,255,0.4);cursor:pointer;"
"font-size:11px;display:flex;align-items:center;justify-content:center;padding:0'>\u2715</button>"
"</div>"
"<div class='btns' id='bt'></div></div>"
"<script>"
"var iv=null,sec=0;"
"function s(a){window.webkit.messageHandlers.sh.postMessage(a)}"
"function fit(){var c=document.getElementById('card');"
"s('size:'+Math.ceil(c.offsetTop+c.offsetHeight+6))}"
"document.addEventListener('mousedown',function(e){"
"if(e.button!==0||e.target.closest('button'))return;"
"e.preventDefault();s('drag')});"
"function setState(d){"
"clearInterval(iv);iv=null;sec=0;"
"document.getElementById('tm').textContent='';"
"document.getElementById('bt').innerHTML='';"
"if(!d){document.getElementById('card').classList.remove('on');return}"
"document.getElementById('ti').textContent=d.title||'';"
"document.getElementById('su').textContent=d.sub||'';"
"document.getElementById('dot').className='dot '+(d.dot||'green');"
"if(d.timer){iv=setInterval(function(){"
"sec++;var m=Math.floor(sec/60),s=sec%60;"
"document.getElementById('tm').textContent=m+':'+(s<10?'0':'')+s"
"},1000)}"
"(d.buttons||[]).forEach(function(b){"
"var el=document.createElement('button');"
"el.textContent=b.label;el.className=b.p?'p':'sec';"
"el.onclick=function(){s(b.a)};document.getElementById('bt').appendChild(el)"
"});"
"document.getElementById('card').classList.add('on');"
"fit()"
"}"
"</script></body></html>";

// ── C API ──────────────────────────────────────────────────────────────────

static const CGFloat kOverlayW = 412;   // card 400 + 6 px margin each side
static const CGFloat kOverlayH = 152;   // initial height; shrinks to the card via fit()
static NSString *const kOverlayPosKey = @"SHOverlayTopRight";

// The screen that holds point p, else the main screen.
static NSScreen *overlay_screen_for(NSPoint p) {
    for (NSScreen *sc in [NSScreen screens]) {
        if (NSPointInRect(p, sc.frame)) return sc;
    }
    return [NSScreen mainScreen];
}

// Top-right corner of the panel: the one the user dragged it to, else the
// top-right of the screen that has the menu bar focus.
static NSPoint overlay_anchor(void) {
    NSString *saved = [[NSUserDefaults standardUserDefaults] stringForKey:kOverlayPosKey];
    if (saved.length) {
        NSPoint p = NSPointFromString(saved);
        for (NSScreen *sc in [NSScreen screens]) {
            if (NSPointInRect(NSMakePoint(p.x - 1, p.y - 1), sc.visibleFrame)) return p;
        }
    }
    NSRect vf = [NSScreen mainScreen].visibleFrame;
    return NSMakePoint(NSMaxX(vf) - 2, NSMaxY(vf) - 2);
}

// Keep the panel's top-right corner fixed and size it to the visible card,
// so the transparent part of the window no longer swallows clicks.
static void overlay_fit_height(CGFloat h) {
    if (!_gOverlay || h < 20) return;
    NSRect f = _gOverlay.frame;
    NSRect nf = NSMakeRect(NSMinX(f), NSMaxY(f) - h, NSWidth(f), h);
    [_gOverlay setFrame:nf display:YES];
}

static void overlay_save_position(void) {
    NSRect f = _gOverlay.frame;
    [[NSUserDefaults standardUserDefaults]
        setObject:NSStringFromPoint(NSMakePoint(NSMaxX(f), NSMaxY(f)))
           forKey:kOverlayPosKey];
}

// Move the panel with the mouse until the button is released.  Started from
// the web view's mousedown, which reaches us asynchronously, so bail out if
// the button is already up.
static id _gDragMonitor = nil;
static void overlay_begin_drag(void) {
    if (!_gOverlay || _gDragMonitor) return;
    if (([NSEvent pressedMouseButtons] & 1) == 0) return;
    NSPoint startMouse  = [NSEvent mouseLocation];
    NSPoint startOrigin = _gOverlay.frame.origin;
    _gDragMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:
                        NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp
                     handler:^NSEvent *(NSEvent *ev) {
        NSPoint m = [NSEvent mouseLocation];
        NSPoint o = NSMakePoint(startOrigin.x + (m.x - startMouse.x),
                                startOrigin.y + (m.y - startMouse.y));
        [_gOverlay setFrameOrigin:o];
        if (ev.type == NSEventTypeLeftMouseUp) {
            // Snap back inside the screen the mouse ended on.
            NSRect vf = overlay_screen_for(m).visibleFrame;
            NSRect f  = _gOverlay.frame;
            f.origin.x = MAX(NSMinX(vf), MIN(f.origin.x, NSMaxX(vf) - NSWidth(f)));
            f.origin.y = MAX(NSMinY(vf), MIN(f.origin.y, NSMaxY(vf) - NSHeight(f)));
            [_gOverlay setFrameOrigin:f.origin];
            overlay_save_position();
            [NSEvent removeMonitor:_gDragMonitor];
            _gDragMonitor = nil;
        }
        return ev;
    }];
}

void overlay_ensure_created(void) {
    if (_gOverlay) return;

    CGFloat w = kOverlayW, h = kOverlayH;
    NSPoint tr = overlay_anchor();
    NSRect frame = NSMakeRect(tr.x - w, tr.y - h, w, h);

    _gOverlay = [[NSPanel alloc]
        initWithContentRect:frame
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered
        defer:NO];

    _gOverlay.level               = NSFloatingWindowLevel;
    _gOverlay.opaque              = NO;
    _gOverlay.backgroundColor     = [NSColor clearColor];
    _gOverlay.hasShadow           = NO;
    // ignoresMouseEvents intentionally NOT set — the panel is sized to the card
    // (see overlay_fit_height), so it only takes clicks on what is visible.
    _gOverlay.collectionBehavior  =
        NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorStationary       |
        NSWindowCollectionBehaviorIgnoresCycle;
    [_gOverlay setAnimationBehavior:NSWindowAnimationBehaviorNone];

    // WKWebView
    WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
    [cfg.userContentController addScriptMessageHandler:
        (_gODel = [[_SHOverlayDelegate alloc] init]) name:@"sh"];

    _gWebView = [[WKWebView alloc] initWithFrame:NSMakeRect(0, 0, w, h) configuration:cfg];
    [_gWebView setValue:@NO forKey:@"drawsBackground"];
    _gWebView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _gOverlay.contentView = _gWebView;

    [_gWebView loadHTMLString:overlayHTML baseURL:nil];
}

void overlay_set_state(const char *jsonCStr) {
    NSString *json = [NSString stringWithUTF8String:jsonCStr];
    dispatch_async(dispatch_get_main_queue(), ^{
        overlay_ensure_created();
        NSString *js = [NSString stringWithFormat:@"setState(%@)", json];
        [_gWebView evaluateJavaScript:js completionHandler:nil];
        [_gOverlay orderFrontRegardless];
    });
}

void overlay_warmup(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        overlay_ensure_created();
    });
}

void overlay_hide_c(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!_gOverlay) return;
        NSString *js = @"setState(null)";
        [_gWebView evaluateJavaScript:js completionHandler:nil];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC),
            dispatch_get_main_queue(), ^{
                [_gOverlay orderOut:nil];
            });
    });
}

void overlay_set_mouse(int ignore) {
    dispatch_async(dispatch_get_main_queue(), ^{
        _gOverlay.ignoresMouseEvents = (BOOL)ignore;
    });
}

void overlay_open(const char *pathCStr) {
    NSString *path = [NSString stringWithUTF8String:pathCStr];
    dispatch_async(dispatch_get_main_queue(), ^{
        [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:path]];
    });
}
