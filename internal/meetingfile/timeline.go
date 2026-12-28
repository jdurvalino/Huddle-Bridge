// Package meetingfile builds the meeting.json written next to each recording:
// who spoke and when, relative to the recorded audio.
package meetingfile

import (
	"math"
	"slices"
	"sort"
	"sync"
	"time"
)

// Change is the set of people speaking from Offset on (empty = silence).
type Change struct {
	Offset   time.Duration
	Speakers []string
}

// Turn is one uninterrupted stretch of one person speaking.
type Turn struct {
	Name       string
	Start, End time.Duration
}

// Collector gathers speaker changes while a meeting is on. Only what happens
// during the recording is kept. Safe for concurrent use.
type Collector struct {
	mu        sync.Mutex
	recording bool
	before    []string // speaking when the recording starts
	changes   []Change
}

// Reset forgets everything; call it when a new meeting is detected.
func (c *Collector) Reset() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.recording, c.before, c.changes = false, nil, nil
}

// Begin marks the start of the recording.
func (c *Collector) Begin() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.recording = true
}

// Add registers a change. A negative offset means no recording was running.
func (c *Collector) Add(offset time.Duration, speakers []string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if offset >= 0 {
		c.changes = append(c.changes, Change{offset, speakers})
	} else if !c.recording && len(c.changes) == 0 {
		c.before = speakers
	}
}

// Take returns the changes of the recording that just ended and forgets them,
// so they cannot reach the next one.
func (c *Collector) Take() []Change {
	c.mu.Lock()
	defer c.mu.Unlock()
	out := append([]Change{{0, c.before}}, c.changes...)
	c.recording, c.before, c.changes = false, nil, nil
	return out
}

// Clean orders the changes, drops repeated ones and everything outside the
// audio, which is length long.
func Clean(changes []Change, length time.Duration) []Change {
	var out []Change
	var last time.Duration
	for _, ch := range changes {
		if ch.Offset < last {
			ch.Offset = last
		}
		if ch.Offset >= length {
			break
		}
		last = ch.Offset
		ch.Speakers = sortedUnique(ch.Speakers)
		if n := len(out); n > 0 && out[n-1].Offset == ch.Offset {
			out = out[:n-1] // replaced before it lasted any time
		}
		if n := len(out); (n == 0 && len(ch.Speakers) == 0) ||
			(n > 0 && slices.Equal(out[n-1].Speakers, ch.Speakers)) {
			continue
		}
		out = append(out, ch)
	}
	return out
}

// Turns turns clean changes into one entry per stretch of speech, by start
// time. People speaking at the same time get overlapping turns. A turn still
// open at the end lasts until the end of the audio.
func Turns(changes []Change, length time.Duration) []Turn {
	open := map[string]time.Duration{}
	var out []Turn
	closeAll := func(at time.Duration, keep []string) {
		for name, start := range open {
			if !slices.Contains(keep, name) {
				out = append(out, Turn{name, start, at})
				delete(open, name)
			}
		}
	}
	for _, ch := range changes {
		closeAll(ch.Offset, ch.Speakers)
		for _, name := range ch.Speakers {
			if _, ok := open[name]; !ok {
				open[name] = ch.Offset
			}
		}
	}
	closeAll(length, nil)
	sort.Slice(out, func(i, j int) bool {
		if out[i].Start != out[j].Start {
			return out[i].Start < out[j].Start
		}
		return out[i].Name < out[j].Name
	})
	return out
}

// Names lists who has at least one turn, sorted.
func Names(turns []Turn) []string {
	var names []string
	for _, t := range turns {
		names = append(names, t.Name)
	}
	return sortedUnique(names)
}

func sortedUnique(names []string) []string {
	out := append([]string{}, names...)
	slices.Sort(out)
	return slices.Compact(out)
}

// SpeakerAt returns who spoke longest between start and end seconds, or "".
func SpeakerAt(turns []Turn, start, end float64) string {
	total := map[string]float64{}
	best := ""
	for _, t := range turns {
		overlap := math.Min(end, t.End.Seconds()) - math.Max(start, t.Start.Seconds())
		if overlap <= 0 {
			continue
		}
		total[t.Name] += overlap
		if best == "" || total[t.Name] > total[best] {
			best = t.Name
		}
	}
	return best
}
