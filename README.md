# Huddle Bridge

Based on side-huddle by Ken Chau (MIT license, kept in `LICENSE`). Huddle Bridge is the macOS menu-bar recorder that feeds a meeting pipeline: it detects Teams, Zoom and Google Meet meetings, records the audio locally and leaves each meeting in its own folder, with a `meeting.json` that tells a folder watcher the recording is complete.

## What changed from side-huddle (phase 1)

### Recording popup
- The popup window is sized to its card, so clicks around it reach the app below instead of being blocked.
- It can be dragged, and its position is remembered between meetings.

### Menu bar
- **Stop Recording** now stops the recording in progress.
- **Record Meetings Automatically** starts recording as soon as a meeting is detected, with no popup click (off by default).
- **Transcribe Locally (Whisper)** turns local transcription after each meeting on or off (off by default).
- **Detect Speakers (needs Accessibility)** turns on the speaker detector, which names who is talking (off by default). macOS asks for the Accessibility permission only when you turn it on. A change applies from the next meeting.
- **Transcription Language**: Automatic, Português or English. Any choice other than English uses the multilingual model `ggml-small.bin` when it is installed.
- The menu no longer stays stuck in "recording" when nothing was captured.

### Output for a meeting pipeline
Recordings still go to `~/Documents/SideHuddle`, one folder per meeting. `meeting.json` is written last, to a temporary name and then renamed, so a watcher never sees a half-written file. Its fields:

| Field | Content |
|---|---|
| `version` | Format version (1) |
| `app`, `title` | Meeting app and window title |
| `detected_at`, `recording_started`, `recording_ended`, `duration_sec` | Times of the meeting and the recording |
| `files` | WAV file names by stream: `mixed`, `others`, `self` |
| `participants` | Names seen speaking (only with **Detect Speakers** on) |
| `speaker_timeline` | `offset_sec` from the start of the recording and the `speakers` at that moment; empty list means silence (only with **Detect Speakers** on) |

### Core and packaging
- WAV files are written through a buffer, and an empty recording now ends cleanly.
- The library can turn speaker detection off (`set_speaker_detection` in Rust, `side_huddle_set_speaker_detection` in C, `SetSpeakerDetection` in Go). It stays on by default for library users; the app turns it off unless **Detect Speakers** is on.
- The app is named Huddle Bridge, with bundle id `com.jdurvalino.huddle-bridge`.
- Without an Apple Developer ID certificate, `packaging/macos/package.sh` signs the app ad-hoc. The signing identity comes from environment variables.
- `package.sh` builds the Apple Silicon (arm64) app on an Intel Mac too.
- GitHub Actions (`build-macos.yml`) builds and packages an ad-hoc DMG on every push, on an Intel runner, and keeps it as the `dmg` artifact for 7 days. It can also be started by hand with **Run workflow**.

## Install

Requires macOS 14.2 or later on Apple Silicon.

### Homebrew

```bash
brew tap jdurvalino/huddle-bridge https://github.com/jdurvalino/Huddle-Bridge
brew install --cask huddle-bridge
```

Update with `brew upgrade --cask huddle-bridge`. The cask lives in `Casks/huddle-bridge.rb` in this repository.

### DMG

1. Download `HuddleBridge-<version>.dmg` from [Releases](https://github.com/jdurvalino/Huddle-Bridge/releases/latest). `SHA256SUMS.txt` in the same release has its checksum.
2. Open it and drag **Huddle Bridge** to Applications.

### First launch

The app is ad-hoc signed and not notarized, so macOS blocks the first launch. Open **System Settings › Privacy & Security** and choose **Open Anyway**.

### Publishing a new version

1. Create the release `vX.Y.Z` from `main` (Releases page or `git push origin vX.Y.Z`). **Release macOS App** builds the DMG and attaches it with `SHA256SUMS.txt`.
2. Update `version` and `sha256` in `Casks/huddle-bridge.rb` with the values from `SHA256SUMS.txt` and push to `main`.

## Permissions

| Permission | Needed? | Used for |
|---|---|---|
| Microphone | Yes | Recording your voice (`self` stream) |
| Screen & System Audio Recording | Yes | Capturing the meeting audio (`others` stream) and reading meeting window titles |
| Accessibility | No | Only the speaker detector, which reads the names on Teams participant tiles. It is off by default and asked for only when you turn on **Detect Speakers**. Without it, detection, recording and transcription still work, but `participants` and `speaker_timeline` stay empty |

Microphone and Screen Recording may be asked again after each update, because ad-hoc signed builds change identity.

## Build locally

```bash
bash packaging/macos/package.sh arm64 0.0.0
```

The DMG is written to `dist/`.

---

# Library

The meeting detection and recording core (the side-huddle library) detects Teams, Zoom, and Google Meet meetings on your local machine and captures the audio as a WAV file. No cloud, no API keys, no bot joining the call: it runs invisibly using native OS audio APIs.

**Supported platforms:** macOS (full) · Windows (stub) · Linux (stub)

---

## Huddle Bridge app

**macOS menu-bar app** that automatically detects meetings, records 3-stream audio (mixed, others, self), and can transcribe locally with Whisper. No cloud. No API key.

See [Install](#install) at the top of this page for Homebrew and the DMG.

---

## Library

For developers who want to embed meeting detection and recording in their own apps.

### Quick start

```bash
# Build everything and run the app
make run
```

Pick your language:

<table>
<tr><th>Go</th><th>Python</th><th>Node.js</th></tr>
<tr>
<td>

```go
listener := sh.New()
listener.On(func(e *sh.Event) {
    if e.Kind == sh.MeetingDetected {
        listener.Record()
    }
})
listener.Start()
```

</td>
<td>

```python
listener = Listener()

@listener.on
def _(event):
    if event.kind == EventKind.MEETING_DETECTED:
        listener.record()

listener.start()
```

</td>
<td>

```js
const listener = new Listener();
listener.on((event) => {
    if (event.kind === "MeetingDetected") {
        listener.record();
    }
});
listener.start();
```

</td>
</tr>
</table>

Full guides: [Go](docs/go.md) · [Python](docs/python.md) · [Node.js](docs/node.md) · [Rust](docs/rust.md) · [C/C++](docs/c.md)

## How it works

1. **Detection** — polls CoreAudio every 300 ms to find processes with active mic input matching known meeting apps (Teams, Zoom, Google Meet, browser-based). A 2-second sustain window avoids false positives.

2. **Window watcher** (macOS) — once a meeting is detected, monitors the meeting window via CoreGraphics. Fires `MeetingEnded` immediately when the window closes rather than waiting for the mic to go quiet.

3. **Recording** — uses a system audio tap (`CATapDescription`, macOS 14.2+) mixed with mic capture. Outputs a mono 16-bit PCM WAV file.

4. **Event emitter** — all lifecycle events fire to registered handlers. Multiple handlers per event are supported.

## Permissions (macOS)

| Permission | Required for | Grant via |
|---|---|---|
| **Screen Recording** | System audio tap (macOS 14.2+) | System Settings → Privacy & Security → Screen Recording |
| **Microphone** | Mic capture | System Settings → Privacy & Security → Microphone |

Detection alone requires no permissions.

## Event lifecycle

Events fire in this order for a recorded meeting:

```
PermissionStatus × N       per-permission status on start()
PermissionsGranted         all required permissions OK
MeetingDetected            meeting mic sustained for 2 s
MeetingUpdated             window title identified (app + title)
RecordingStarted           audio capture began
MeetingEnded               meeting stopped
RecordingEnded             capture stopped, WAV being written
RecordingReady             WAV file written to disk
```

Additional events: `CaptureStatus` (audio/video capture interrupted or resumed), `Error`.

## API

The API is the same across all three language bindings:

| Method | Description |
|---|---|
| `new Listener()` | Create a new listener instance |
| `listener.on(handler)` | Register an event handler (multiple allowed) |
| `listener.autoRecord()` | Record every detected meeting automatically |
| `listener.record()` | Opt in to recording the current meeting (call from `MeetingDetected`) |
| `listener.setSampleRate(hz)` | Set sample rate (default: 16 000) |
| `listener.setOutputDir(path)` | Set output directory for WAV files (default: cwd) |
| `listener.start()` | Begin monitoring for meetings |
| `listener.stop()` | Stop monitoring and cancel any active recording |
| `version()` | Library version string |

## Architecture

[`docs/architecture.dot`](docs/architecture.dot) is a Graphviz DOT file showing the full binding stack — user apps → language bindings → C ABI → Rust core → macOS platform layer → OS APIs.

Render it locally:

```bash
dot -Tsvg docs/architecture.dot -o docs/architecture.svg && open docs/architecture.svg
```

## Repository structure

```
cmd/
  side-huddle/             macOS menu-bar app (the product)
crates/
  side-huddle/             Rust core library (rlib + cdylib)
  side-huddle-node/        napi-rs Node.js native addon
bindings/
  go/                      Go CGo bindings (wraps cdylib)
  python/                  Python ctypes bindings (wraps cdylib)
  node/                    Node.js demo script
include/
  side_huddle.h            C header (for C/C++ consumers)
tools/
  bundle/                  macOS app bundle assets (icon, plist, entitlements)
packaging/
  macos/                   Sign → notarize → staple → DMG pipeline
```

## Build requirements

| Dependency | Version | Notes |
|---|---|---|
| **Rust** | 1.78+ | Targets: `aarch64-apple-darwin`, `x86_64-apple-darwin` |
| **Go** | 1.22+ | For Go bindings and the app |
| **Node.js** | 18+ | For Node.js bindings |
| **Python** | 3.9+ | For Python bindings (pure ctypes, no compilation) |
| **macOS** | 14.2+ | Required for system audio tap; detection works on earlier versions |

## Makefile targets

```
make build               # Debug Rust build + verify Go
make release             # napi build --platform --release (also builds cdylib)
make run                 # Build and run the app
make run-demo-node       # Node.js demo
make run-demo-python     # Python demo
make bundle              # Build .app bundle (ad-hoc signed, for your machine only)
make install             # Install to /Applications
make dist                # Full release: sign + notarize + staple + DMG
make clean
```

## License

See [LICENSE](LICENSE).
