//! Maps moments in time to positions in a recorded stream.
//!
//! A WAV only holds the samples that were delivered, so "seconds since the
//! recording was requested" is not the same as "seconds into the file": the
//! capture takes a moment to start, and the system can skip buffers.  The
//! clock keeps the capture time of the first sample and one anchor for every
//! point where time and samples drift apart, so a moment observed elsewhere
//! (e.g. a speaker change) can be placed on the WAV itself.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Largest disagreement between time and samples that is left uncorrected.
const TOLERANCE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
struct Anchor {
    at:     Instant,
    sample: u64,
}

struct State {
    anchors:    Vec<Anchor>,
    total:      u64,
    started_at: Option<SystemTime>,
    ended_at:   Option<SystemTime>,
}

pub(crate) struct StreamClock {
    rate:  f64,
    state: Mutex<State>,
}

impl StreamClock {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            rate:  sample_rate.max(1) as f64,
            state: Mutex::new(State {
                anchors:    Vec::new(),
                total:      0,
                started_at: None,
                ended_at:   None,
            }),
        }
    }

    /// Record that `samples` more samples were appended to the stream, the
    /// first of them captured at `at`.
    pub(crate) fn push(&self, at: Instant, samples: usize) {
        if samples == 0 { return; }
        let mut s = self.state.lock().unwrap();
        match s.anchors.last() {
            None => {
                s.started_at = wall_time(at);
                s.anchors.push(Anchor { at, sample: 0 });
            }
            Some(last) => {
                let expected = last.sample as f64
                    + at.saturating_duration_since(last.at).as_secs_f64() * self.rate;
                if (expected - s.total as f64).abs() > TOLERANCE.as_secs_f64() * self.rate {
                    let sample = s.total;
                    s.anchors.push(Anchor { at, sample });
                }
            }
        }
        s.total += samples as u64;
        s.ended_at = wall_time(at + Duration::from_secs_f64(samples as f64 / self.rate));
    }

    /// Position in the stream at the moment `t`, or `None` when `t` is before
    /// the first sample (or nothing was captured yet).  Never past the audio
    /// received so far.
    pub(crate) fn position(&self, t: Instant) -> Option<Duration> {
        let s = self.state.lock().unwrap();
        let next = s.anchors.partition_point(|a| a.at <= t);
        let anchor = s.anchors.get(next.checked_sub(1)?)?;
        let limit = s.anchors.get(next).map_or(s.total, |a| a.sample);
        let sample = anchor.sample as f64
            + t.saturating_duration_since(anchor.at).as_secs_f64() * self.rate;
        Some(Duration::from_secs_f64(sample.min(limit as f64) / self.rate))
    }

    /// Wall-clock time of the first sample.
    pub(crate) fn started_at(&self) -> Option<SystemTime> {
        self.state.lock().unwrap().started_at
    }

    /// Wall-clock time just after the last sample.
    pub(crate) fn ended_at(&self) -> Option<SystemTime> {
        self.state.lock().unwrap().ended_at
    }

    /// Length of the stream, i.e. of the WAV.
    pub(crate) fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.state.lock().unwrap().total as f64 / self.rate)
    }
}

fn wall_time(at: Instant) -> Option<SystemTime> {
    let now = Instant::now();
    match now.checked_duration_since(at) {
        Some(ago) => SystemTime::now().checked_sub(ago),
        None      => SystemTime::now().checked_add(at.duration_since(now)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// 16 kHz stream fed with 10 ms buffers from `from` for `n` buffers.
    fn feed(c: &StreamClock, from: Instant, n: u32) {
        for i in 0..n { c.push(from + 10 * i * MS, 160); }
    }

    fn pos_ms(c: &StreamClock, t: Instant) -> Option<u128> {
        c.position(t).map(|d| d.as_millis())
    }

    #[test]
    fn zero_is_the_first_sample_not_the_request() {
        let requested = Instant::now();
        let first = requested + 700 * MS;
        let c = StreamClock::new(16_000);
        assert_eq!(pos_ms(&c, first), None);
        feed(&c, first, 200);
        assert_eq!(pos_ms(&c, requested), None);
        assert_eq!(pos_ms(&c, first), Some(0));
        assert_eq!(pos_ms(&c, first + 1500 * MS), Some(1500));
        assert_eq!(c.duration(), 2000 * MS);
    }

    #[test]
    fn skipped_buffers_do_not_shift_what_comes_after() {
        let t0 = Instant::now();
        let c = StreamClock::new(16_000);
        feed(&c, t0, 100);                 // 0–1 s of audio
        feed(&c, t0 + 4000 * MS, 100);     // 3 s missing, then 1 s more
        assert_eq!(pos_ms(&c, t0 + 500 * MS), Some(500));
        assert_eq!(pos_ms(&c, t0 + 2500 * MS), Some(1000)); // inside the hole
        assert_eq!(pos_ms(&c, t0 + 4500 * MS), Some(1500));
        assert_eq!(c.duration(), 2000 * MS);
    }

    #[test]
    fn slow_device_clock_is_followed() {
        // Device runs 0.1 % slow: 10 ms of samples every 10.01 ms, 30 minutes.
        let t0 = Instant::now();
        let c = StreamClock::new(16_000);
        for i in 0..180_000u64 { c.push(t0 + Duration::from_micros(10_010 * i), 160); }
        let t = t0 + Duration::from_micros(10_010 * 179_000);
        let real = 1_790_000i128;
        let got = pos_ms(&c, t).unwrap() as i128;
        assert!((got - real).abs() <= 60, "off by {} ms", got - real);
    }

    #[test]
    fn never_points_past_the_audio() {
        let t0 = Instant::now();
        let c = StreamClock::new(16_000);
        feed(&c, t0, 10);
        assert_eq!(pos_ms(&c, t0 + 5000 * MS), Some(100));
    }

    #[test]
    fn wall_times_match_the_audio_length() {
        let c = StreamClock::new(16_000);
        assert!(c.started_at().is_none() && c.ended_at().is_none());
        feed(&c, Instant::now(), 100);
        let d = c.ended_at().unwrap().duration_since(c.started_at().unwrap()).unwrap();
        assert!(d >= 999 * MS && d <= 1010 * MS, "{d:?}");
    }
}
