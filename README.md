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
- **Detect Speakers (needs Accessibility)** turns on the speaker detector, which names who is talking in Teams (off by default). macOS asks for the Accessibility permission only when you turn it on. A change applies from the next meeting.
- **Transcription Language**: Automatic, Português or English. Any choice other than English uses the multilingual model `ggml-small.bin` when it is installed.
- The menu no longer stays stuck in "recording" when nothing was captured.

### Output for a meeting pipeline
Recordings still go to `~/Documents/SideHuddle`, one folder per meeting. `meeting.json` is written last, to a temporary name and then renamed, so a watcher never sees a half-written file. Its fields:

| Field | Content |
|---|---|
| `version` | Format version (2). Version 1 had unreliable names and times |
| `app`, `title` | Meeting app and meeting name, taken from the title of the meeting window, without organisation or account. `title` is missing when it is not clear which window is the meeting |
| `detected_at` | When the meeting was detected |
| `recording_started`, `recording_ended`, `duration_sec` | Capture time of the first and last sample, with time zone, and length of the audio |
| `files` | WAV file names by stream: `mixed`, `others`, `self` |
| `time_zero` | What `recording_started` and every offset are relative to: `others_first_sample` normally, `self_first_sample` when no meeting audio was captured, `recording_requested` when there is no audio time at all |
| `stream_start_sec`, `stream_duration_sec` | Where each WAV begins on that scale, and how long it is. The microphone starts a moment after the meeting audio, so `self` is usually above 0. `mixed` joins both files at their first sample |
| `recorded_by` | Full name of the macOS account, to match the `self` stream. It can differ from the name in Teams |
| `participants` | Names seen speaking |
| `visible_participants` | Names seen on participant tiles, whether they spoke or not. Teams does not show everyone in large meetings |
| `speaker_turns` | One entry per stretch of speech, by start time: `name`, `start_sec`, `end_sec`. People speaking at the same time overlap |
| `speaker_timeline` | The same information as changes: `offset_sec` and the `speakers` from then on; empty list means nobody |
| `speaker_detection` | `enabled`; `accessibility`, whether macOS allowed reading the tiles; `frames`, how many times the window was examined; `frames_without_tiles`, how many of those showed no participant tile (window hidden, nobody else in the meeting yet, no Accessibility permission, app other than Teams); `interval_sec`, average time between two looks |

The names and speech fields are filled only with **Detect Speakers** on. Example, with invented names:

```json
{
  "version": 2,
  "app": "Microsoft Teams",
  "title": "Reunião de exemplo",
  "detected_at": "2026-12-18T15:05:55.25-03:00",
  "recording_started": "2026-12-18T15:06:00.25-03:00",
  "recording_ended": "2026-12-18T15:06:10.25-03:00",
  "duration_sec": 10,
  "files": {
    "mixed": "Reunião de exemplo.wav",
    "others": "Reunião de exemplo-others.wav",
    "self": "Reunião de exemplo-self.wav"
  },
  "participants": ["Ana Exemplo", "Bruno Exemplo"],
  "speaker_timeline": [
    {"offset_sec": 1.25, "speakers": ["Bruno Exemplo"]},
    {"offset_sec": 3, "speakers": ["Ana Exemplo", "Bruno Exemplo"]},
    {"offset_sec": 4, "speakers": ["Ana Exemplo"]},
    {"offset_sec": 6, "speakers": []}
  ],
  "time_zero": "others_first_sample",
  "stream_start_sec": {"others": 0, "self": 0.42},
  "stream_duration_sec": {"others": 10, "self": 9.58},
  "speaker_turns": [
    {"name": "Bruno Exemplo", "start_sec": 1.25, "end_sec": 4},
    {"name": "Ana Exemplo", "start_sec": 3, "end_sec": 6}
  ],
  "visible_participants": ["Ana Exemplo", "Bruno Exemplo", "Davi Exemplo"],
  "recorded_by": "Carla Exemplo",
  "speaker_detection": {
    "enabled": true,
    "accessibility": true,
    "source": "teams_window",
    "frames": 50,
    "frames_without_tiles": 2,
    "interval_sec": 0.2
  }
}
```

#### Which window is the meeting

Teams keeps its main window (chat, calendar…) open beside the meeting. One rule, in `meeting_window.rs`, tells them apart by their titles, and the recording title, the end of the recording and the speaker detector all use it:

- A title that starts with a tab name in English, Portuguese or Spanish, like `Chat | …`, is the main window.
- When in doubt, for example with two windows that could be a meeting, the title is left out and the recording ends by the audio, up to about 20 seconds after the call.
- Only closing the meeting window itself ends the recording early, and only if no other window could be the meeting. Closing the main window, minimising the meeting or switching to the compact view does not.

#### How speech is detected

Several times a second, the app takes a picture of the meeting window and looks at each participant tile on its own. Someone counts as speaking when their tile shows the Teams speaking ring: a thin blue-violet line of a single colour around the tile, or around the avatar when the camera is off. Colourful cameras, photos and avatars, the yellow raised-hand border and flashes elsewhere in the window do not count. In an English Teams, the muted state in the tile's accessibility text also rules a person out.

- Turn times come from the ring, so they include the delay with which Teams shows and hides it, plus up to one `interval_sec`. They are not measured from the voice.
- The accepted colour and shape of the ring are estimates, not yet calibrated against real meetings. To see what is measured on each tile, with no names, quit the app and start it with `open -a HuddleBridge --env HUDDLE_SPEAKER_DEBUG=1 --stderr /tmp/huddle-speaker.log`.
- A ring over a picture of almost the same colour can be missed. People with no readable name are left out.
- A failure in the detector never stops or delays the recording; the lists just stay empty.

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
brew trust --cask jdurvalino/huddle-bridge/huddle-bridge
brew install --cask huddle-bridge
```

Homebrew 6 refuses casks from outside its official taps until you trust them; `brew trust` does that for this cask only. If Huddle Bridge was installed from the DMG before, add `--force` to the install command to replace it.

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
| Accessibility | No | Only the speaker detector, which reads the names on Teams participant tiles. It is off by default and asked for only when you turn on **Detect Speakers**. Without it, detection, recording and transcription still work, but `participants` and `speaker_timeline` stay empty. After an update, macOS may keep an old permission that no longer works: remove **Huddle Bridge** from the Accessibility list and allow it again |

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

2. **Window watcher** (macOS) — once a meeting is detected, finds the meeting window by its title and follows it. Fires `MeetingEnded` a few seconds after that window closes rather than waiting for the mic to go quiet.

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
MeetingUpdated             meeting window title found or changed (app + title)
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
