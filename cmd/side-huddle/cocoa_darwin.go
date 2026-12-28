//go:build darwin

package main

/*
#cgo CFLAGS: -fobjc-arc
#cgo LDFLAGS: -framework AppKit -framework Foundation -framework UserNotifications -framework ServiceManagement -framework AVFoundation -framework CoreGraphics -framework ScreenCaptureKit -framework ApplicationServices
#include <stdint.h>
#include <stdlib.h>
void sh_cocoa_activate(void);
void sh_cocoa_run(void);
void sh_cocoa_terminate(void);
void sh_cocoa_notify(const char *title, const char *body);
void sh_cocoa_set_recording(int recording, const char *app, const char *title);
int sh_pref_bool(const char *key);
char *sh_pref_string(const char *key);
*/
import "C"

import (
	"runtime"
	"unsafe"
)

func init() {
	// Pin the Go main goroutine to the OS main thread — Cocoa's NSApp run
	// loop must execute there, and any AppKit call from a different thread
	// is undefined behavior.
	runtime.LockOSThread()
}

// cocoaActivate initializes NSApplication with a Regular activation policy
// and brings the app to the foreground. Must be called on the main thread.
func cocoaActivate() { C.sh_cocoa_activate() }

// cocoaRun blocks on [NSApp run] until cocoaTerminate is called. Pumps the
// Cocoa event loop so permission dialogs render, gain focus, and the Dock
// icon stops bouncing.
func cocoaRun() { C.sh_cocoa_run() }

// cocoaTerminate asks NSApp to exit its run loop. Safe to call from any
// goroutine — it hops to the main queue internally.
func cocoaTerminate() { C.sh_cocoa_terminate() }

// cocoaNotify posts a local macOS notification (banner + default sound).
// Safe to call from any goroutine. First call triggers a one-time TCC
// authorization prompt; subsequent calls are silent.
func cocoaNotify(title, body string) {
	ct := C.CString(title)
	cb := C.CString(body)
	defer C.free(unsafe.Pointer(ct))
	defer C.free(unsafe.Pointer(cb))
	C.sh_cocoa_notify(ct, cb)
}

// cocoaSetRecording flips the menu-bar icon + title to reflect an in-progress
// meeting recording. Pass recording=false to return to the idle waveform icon.
// Safe from any goroutine — the native side hops to the main queue internally.
func cocoaSetRecording(recording bool, app, title string) {
	var r C.int
	if recording {
		r = 1
	}
	ca := C.CString(app)
	ct := C.CString(title)
	defer C.free(unsafe.Pointer(ca))
	defer C.free(unsafe.Pointer(ct))
	C.sh_cocoa_set_recording(r, ca, ct)
}

// prefBool reads a boolean user preference set from the menu (NSUserDefaults).
func prefBool(key string) bool {
	ck := C.CString(key)
	defer C.free(unsafe.Pointer(ck))
	return C.sh_pref_bool(ck) != 0
}

// prefString reads a string user preference; "" when unset.
func prefString(key string) string {
	ck := C.CString(key)
	defer C.free(unsafe.Pointer(ck))
	cv := C.sh_pref_string(ck)
	if cv == nil {
		return ""
	}
	defer C.free(unsafe.Pointer(cv))
	return C.GoString(cv)
}
