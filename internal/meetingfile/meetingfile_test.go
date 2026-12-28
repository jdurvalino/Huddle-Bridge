package meetingfile

// All names are invented.

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

const ms = time.Millisecond

func sample(changes []Change) Input {
	loc := time.FixedZone("BRT", -3*3600)
	t0 := time.Date(2026, 12, 18, 15, 6, 0, 250*int(ms), loc)
	return Input{
		App: "Microsoft Teams", Title: "Reunião de exemplo",
		DetectedAt: t0.Add(-5 * time.Second),
		Requested:  t0.Add(-800 * ms),
		Files:      map[string]string{"others": "x-others.wav"},
		Others:     Stream{t0, t0.Add(10 * time.Second), 10 * time.Second},
		Self:       Stream{t0.Add(420 * ms), t0.Add(10 * time.Second), 9580 * ms},
		RecordedBy: "Carla Exemplo",
		Visible:    []string{"Bruno Exemplo", "Ana Exemplo", "Davi Exemplo"},
		Changes:    changes,
		Detection:  Detection{Frames: 50, FramesWithoutTiles: 2, Interval: 200 * ms, Accessibility: true},
	}
}

func decode(t *testing.T, in Input) document {
	t.Helper()
	data, err := in.Encode()
	if err != nil {
		t.Fatal(err)
	}
	var d document
	if err := json.Unmarshal(data, &d); err != nil {
		t.Fatal(err)
	}
	return d
}

func TestRecordingKeepsOnlyItsOwnSpeech(t *testing.T) {
	var c Collector
	// First meeting: the popup is skipped, nothing is recorded.
	c.Reset()
	c.Add(-1, []string{"Outra Pessoa"})

	// Second meeting: Ana is already speaking when the recording starts.
	c.Reset()
	c.Add(-1, []string{"Bruno Exemplo"})
	c.Add(-1, []string{"Ana Exemplo"})
	c.Begin()
	c.Add(3*time.Second, nil)
	c.Add(4*time.Second, []string{"Bruno Exemplo"})
	c.Add(-1, []string{"Fora da Gravação"}) // after Stop Recording
	got := Turns(Clean(c.Take(), 6*time.Second), 6*time.Second)
	want := []Turn{{"Ana Exemplo", 0, 3 * time.Second}, {"Bruno Exemplo", 4 * time.Second, 6 * time.Second}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}

	// Third meeting: nothing is left over, even without Reset.
	c.Begin()
	if got := Clean(c.Take(), time.Minute); len(got) != 0 {
		t.Fatalf("left over: %v", got)
	}
}

func TestOneSpeakerAllAlongThenStop(t *testing.T) {
	var c Collector
	c.Reset()
	c.Add(-1, []string{"Ana Exemplo"})
	c.Begin()
	c.Add(-1, nil)
	got := Turns(Clean(c.Take(), 5*time.Second), 5*time.Second)
	if want := []Turn{{"Ana Exemplo", 0, 5 * time.Second}}; !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestSimultaneousSpeechOverlaps(t *testing.T) {
	d := decode(t, sample([]Change{
		{0, nil},
		{1250 * ms, []string{"Bruno Exemplo"}},
		{3 * time.Second, []string{"Ana Exemplo", "Bruno Exemplo"}},
		{4 * time.Second, []string{"Ana Exemplo"}},
		{5 * time.Second, []string{"Ana Exemplo"}},
		{6 * time.Second, nil},
		{12 * time.Second, []string{"Davi Exemplo"}}, // past the audio
	}))
	want := []turnJSON{{"Bruno Exemplo", 1.25, 4}, {"Ana Exemplo", 3, 6}}
	if !reflect.DeepEqual(d.SpeakerTurns, want) {
		t.Fatalf("turns %v", d.SpeakerTurns)
	}
	if len(d.SpeakerTimeline) != 4 || d.SpeakerTimeline[0].OffsetSec != 1.25 {
		t.Fatalf("timeline %v", d.SpeakerTimeline)
	}
	if !reflect.DeepEqual(d.Participants, []string{"Ana Exemplo", "Bruno Exemplo"}) ||
		len(d.VisibleParticipants) != 3 {
		t.Fatalf("participants %v, visible %v", d.Participants, d.VisibleParticipants)
	}
}

func TestTurnsAreOrderedAndNeverEmpty(t *testing.T) {
	d := decode(t, sample([]Change{
		{0, []string{"Bruno Exemplo"}},
		{0, []string{"Ana Exemplo"}}, // replaced at the same instant
		{2 * time.Second, []string{"Bruno Exemplo"}},
		{1990 * ms, nil}, // slightly out of order
	}))
	last := 0.0
	for _, tr := range d.SpeakerTurns {
		if tr.EndSec <= tr.StartSec || tr.StartSec < last {
			t.Fatalf("bad turn %v in %v", tr, d.SpeakerTurns)
		}
		last = tr.StartSec
	}
	if len(d.SpeakerTurns) != 1 {
		t.Fatalf("turns %v", d.SpeakerTurns)
	}
}

func TestTimesStartAtTheFirstSample(t *testing.T) {
	in := sample(nil)
	d := decode(t, in)
	if d.TimeZero != zeroOthers || !d.RecordingStarted.Equal(in.Others.Started) ||
		!d.RecordingEnded.Equal(in.Others.Ended) || d.DurationSec != 10 {
		t.Fatalf("%+v", d)
	}
	if d.StreamStartSec["others"] != 0 || d.StreamStartSec["self"] != 0.42 ||
		d.StreamDurationSec["self"] != 9.58 {
		t.Fatalf("streams %v %v", d.StreamStartSec, d.StreamDurationSec)
	}
	if got := d.RecordingStarted.Format(time.RFC3339Nano); got != "2026-12-18T15:06:00.25-03:00" {
		t.Fatal(got)
	}
}

func TestNoMeetingAudioMeansNoInventedSpeech(t *testing.T) {
	in := sample([]Change{{0, []string{"Ana Exemplo"}}})
	in.Others = Stream{}
	d := decode(t, in)
	if len(d.SpeakerTurns) != 0 || d.TimeZero != zeroSelf || d.StreamStartSec["self"] != 0 {
		t.Fatalf("%+v", d)
	}
}

func TestDetectionOffLeavesEmptyLists(t *testing.T) {
	in := sample(nil)
	in.Visible, in.Detection = nil, Detection{}
	data, err := in.Encode()
	if err != nil {
		t.Fatal(err)
	}
	var raw map[string]any
	if err := json.Unmarshal(data, &raw); err != nil {
		t.Fatal(err)
	}
	for _, k := range []string{"participants", "speaker_timeline", "speaker_turns", "visible_participants"} {
		if v, ok := raw[k].([]any); !ok || len(v) != 0 {
			t.Errorf("%s = %v", k, raw[k])
		}
	}
	if raw["speaker_detection"].(map[string]any)["enabled"] != false {
		t.Error("detection reported as enabled")
	}
	// Every field of version 1 is still there.
	for _, k := range []string{"version", "app", "title", "detected_at", "recording_started",
		"recording_ended", "duration_sec", "files", "participants", "speaker_timeline"} {
		if _, ok := raw[k]; !ok {
			t.Errorf("missing %s", k)
		}
	}
}

func TestWriteLeavesNoTemporaryFile(t *testing.T) {
	dir := t.TempDir()
	if err := Write(dir, sample(nil)); err != nil {
		t.Fatal(err)
	}
	files, _ := filepath.Glob(filepath.Join(dir, "*"))
	hidden, _ := filepath.Glob(filepath.Join(dir, ".*"))
	if len(files) != 1 || filepath.Base(files[0]) != FileName || len(hidden) != 0 {
		t.Fatal(files, hidden)
	}
	if err := Write(filepath.Join(dir, "missing"), sample(nil)); err == nil {
		t.Fatal("no error for a missing folder")
	}
	if _, err := os.Stat(files[0]); err != nil {
		t.Fatal(err)
	}
}

func TestSpeakerAt(t *testing.T) {
	turns := []Turn{{"Ana", 0, 4 * time.Second}, {"Bruno", 4 * time.Second, 5 * time.Second}}
	for _, c := range []struct {
		from, to float64
		want     string
	}{{1, 2, "Ana"}, {3, 4.5, "Ana"}, {3.9, 5, "Bruno"}, {6, 7, ""}} {
		if got := SpeakerAt(turns, c.from, c.to); got != c.want {
			t.Errorf("%v–%v: %q, want %q", c.from, c.to, got, c.want)
		}
	}
}
