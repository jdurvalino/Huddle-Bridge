package meetingfile

import (
	"encoding/json"
	"math"
	"os"
	"path/filepath"
	"time"
)

// FileName is the name of the file inside the meeting folder.
const FileName = "meeting.json"

// Version of the format. 2 added the measured time zero, speaker_turns and the
// fields after speaker_timeline; every field of version 1 is still there.
const Version = 2

// What the times in the file are relative to.
const (
	zeroOthers    = "others_first_sample"
	zeroSelf      = "self_first_sample"
	zeroRequested = "recording_requested"
)

// Stream is one recorded WAV.
type Stream struct {
	Started, Ended time.Time // first sample, just after the last; zero = empty
	Duration       time.Duration
}

// Detection says how the speaker detector did during the recording.
type Detection struct {
	Frames, FramesWithoutTiles int
	Interval                   time.Duration
	Accessibility              bool // macOS allowed reading the tiles
}

// Input is everything that goes into the file.
type Input struct {
	App, Title   string
	DetectedAt   time.Time
	Requested    time.Time         // when the recording was asked for
	Files        map[string]string // stream → file name in the folder
	Others, Self Stream
	RecordedBy   string
	Visible      []string // names on the participant tiles
	Changes      []Change // as returned by Collector.Take
	Detection    Detection
}

type changeJSON struct {
	OffsetSec float64  `json:"offset_sec"`
	Speakers  []string `json:"speakers"` // empty = silence
}

type turnJSON struct {
	Name     string  `json:"name"`
	StartSec float64 `json:"start_sec"`
	EndSec   float64 `json:"end_sec"`
}

type detectionJSON struct {
	Enabled            bool    `json:"enabled"`
	Accessibility      bool    `json:"accessibility"`
	Source             string  `json:"source"`
	Frames             int     `json:"frames"`
	FramesWithoutTiles int     `json:"frames_without_tiles"`
	IntervalSec        float64 `json:"interval_sec"`
}

type document struct {
	Version          int               `json:"version"`
	App              string            `json:"app"`
	Title            string            `json:"title,omitempty"`
	DetectedAt       time.Time         `json:"detected_at"`
	RecordingStarted time.Time         `json:"recording_started"`
	RecordingEnded   time.Time         `json:"recording_ended"`
	DurationSec      int               `json:"duration_sec"`
	Files            map[string]string `json:"files"`
	Participants     []string          `json:"participants"`
	SpeakerTimeline  []changeJSON      `json:"speaker_timeline"`

	TimeZero            string             `json:"time_zero"`
	StreamStartSec      map[string]float64 `json:"stream_start_sec"`
	StreamDurationSec   map[string]float64 `json:"stream_duration_sec"`
	SpeakerTurns        []turnJSON         `json:"speaker_turns"`
	VisibleParticipants []string           `json:"visible_participants"`
	RecordedBy          string             `json:"recorded_by,omitempty"`
	SpeakerDetection    detectionJSON      `json:"speaker_detection"`
}

// SpeechTurns returns the turns that go into the file.
func (in Input) SpeechTurns() []Turn {
	return Turns(Clean(in.Changes, in.Others.Duration), in.Others.Duration)
}

// Encode renders the file.
func (in Input) Encode() ([]byte, error) {
	zero, zeroName := in.Requested, zeroRequested
	switch {
	case !in.Others.Started.IsZero():
		zero, zeroName = in.Others.Started, zeroOthers
	case !in.Self.Started.IsZero():
		zero, zeroName = in.Self.Started, zeroSelf
	}
	ended := in.Others.Ended
	if in.Self.Ended.After(ended) {
		ended = in.Self.Ended
	}
	if ended.IsZero() {
		ended = zero
	}

	doc := document{
		Version:          Version,
		App:              in.App,
		Title:            in.Title,
		DetectedAt:       in.DetectedAt,
		RecordingStarted: zero,
		RecordingEnded:   ended,
		DurationSec:      int(max(in.Others.Duration, in.Self.Duration).Seconds()),
		Files:            in.Files,
		SpeakerTimeline:  []changeJSON{},

		TimeZero:            zeroName,
		StreamStartSec:      map[string]float64{},
		StreamDurationSec:   map[string]float64{},
		SpeakerTurns:        []turnJSON{},
		VisibleParticipants: sortedUnique(in.Visible),
		RecordedBy:          in.RecordedBy,
		SpeakerDetection: detectionJSON{
			Enabled:            in.Detection.Frames > 0,
			Accessibility:      in.Detection.Accessibility,
			Source:             "teams_window",
			Frames:             in.Detection.Frames,
			FramesWithoutTiles: in.Detection.FramesWithoutTiles,
			IntervalSec:        seconds(in.Detection.Interval),
		},
	}
	for name, s := range map[string]Stream{"others": in.Others, "self": in.Self} {
		doc.StreamDurationSec[name] = seconds(s.Duration)
		if !s.Started.IsZero() {
			doc.StreamStartSec[name] = seconds(s.Started.Sub(zero))
		}
	}
	for _, ch := range Clean(in.Changes, in.Others.Duration) {
		doc.SpeakerTimeline = append(doc.SpeakerTimeline, changeJSON{seconds(ch.Offset), ch.Speakers})
	}
	turns := in.SpeechTurns()
	for _, t := range turns {
		doc.SpeakerTurns = append(doc.SpeakerTurns, turnJSON{t.Name, seconds(t.Start), seconds(t.End)})
	}
	doc.Participants = Names(turns)

	data, err := json.MarshalIndent(doc, "", "  ")
	return append(data, '\n'), err
}

// Write puts the file in folder. It is written to a temporary name and renamed
// into place, so a folder watcher never sees a half-written file.
func Write(folder string, in Input) error {
	data, err := in.Encode()
	if err != nil {
		return err
	}
	tmp := filepath.Join(folder, ".meeting.json.tmp")
	if err := os.WriteFile(tmp, data, 0o644); err != nil {
		return err
	}
	return os.Rename(tmp, filepath.Join(folder, FileName))
}

// seconds with millisecond precision.
func seconds(d time.Duration) float64 {
	return math.Round(d.Seconds()*1000) / 1000
}
