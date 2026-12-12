//! Mixes the per-app streams into one 16 kHz mono history (DESIGN.md §4).

use std::sync::Mutex;
use std::time::Duration;

use ringbuf::traits::Consumer;

use super::SAMPLE_RATE;

const RATE: usize = SAMPLE_RATE as usize;
/// Seconds of audio kept in memory. Never written to disk (hard constraint 4).
const HISTORY_SECS: usize = 12;
/// A stream this far ahead of the mixer loses its oldest samples, so a Windows audio
/// clock that runs slightly fast can't slowly build up latency.
const MAX_BACKLOG: usize = RATE / 2;

/// The last 12 s of mixed audio, continuously overwritten.
pub struct History {
    ring: Mutex<Ring>,
}

struct Ring {
    data: Vec<f32>,
    /// Index of the oldest sample, which is also the next one to overwrite.
    pos: usize,
}

impl History {
    pub fn new() -> Self {
        Self {
            ring: Mutex::new(Ring {
                data: vec![0.0; HISTORY_SECS * RATE],
                pos: 0,
            }),
        }
    }

    pub fn push(&self, samples: &[f32]) {
        let mut ring = self.lock();
        let len = ring.data.len();
        for &s in samples {
            let pos = ring.pos;
            ring.data[pos] = s;
            ring.pos = (pos + 1) % len;
        }
    }

    /// The last `secs` seconds (at most 12), oldest first.
    pub fn last(&self, secs: usize) -> Vec<f32> {
        self.newest(Duration::from_secs(secs as u64))
    }

    /// The newest audio of this length (at most 12 s), oldest first.
    pub fn newest(&self, time: Duration) -> Vec<f32> {
        let ring = self.lock();
        let len = ring.data.len();
        let n = (time.as_millis() as usize * RATE / 1000).min(len);
        (0..n)
            .map(|i| ring.data[(ring.pos + len - n + i) % len])
            .collect()
    }

    /// Forgets all audio, e.g. when capture pauses.
    pub fn clear(&self) {
        self.lock().data.fill(0.0);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Ring> {
        // A panic mid-push leaves at worst a few stale samples; keep going.
        self.ring.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Fills `out` with exactly `target` samples: the sum of up to `target` samples from each
/// source. A source that is short contributes silence for the rest, so the history always
/// advances in real time, even when an app delivers nothing.
pub fn mix<'a, C>(target: usize, sources: impl IntoIterator<Item = &'a mut C>, out: &mut Vec<f32>)
where
    C: Consumer<Item = f32> + 'a,
{
    out.clear();
    out.resize(target, 0.0);
    for src in sources {
        let excess = src.occupied_len().saturating_sub(target + MAX_BACKLOG);
        src.skip(excess);
        // zip pulls from `out` first, so it never pops more than `target` samples.
        for (o, s) in out.iter_mut().zip(src.pop_iter()) {
            *o += s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::traits::{Observer, Producer, Split};
    use ringbuf::HeapRb;

    fn source(samples: &[f32]) -> ringbuf::HeapCons<f32> {
        let (mut prod, cons) = HeapRb::new(RATE * 2).split();
        prod.push_slice(samples);
        cons
    }

    #[test]
    fn mix_sums_sources() {
        let mut srcs = [source(&[0.1, 0.2]), source(&[0.3, 0.4])];
        let mut out = Vec::new();
        mix(2, &mut srcs, &mut out);
        assert!((out[0] - 0.4).abs() < 1e-6 && (out[1] - 0.6).abs() < 1e-6);
    }

    #[test]
    fn mix_pads_a_short_source_with_silence() {
        let mut srcs = [source(&[0.5])];
        let mut out = Vec::new();
        mix(3, &mut srcs, &mut out);
        assert_eq!(out, [0.5, 0.0, 0.0]);
    }

    #[test]
    fn mix_keeps_extra_samples_for_the_next_tick() {
        let mut srcs = [source(&[0.1, 0.2, 0.3])];
        let mut out = Vec::new();
        mix(2, &mut srcs, &mut out);
        mix(2, &mut srcs, &mut out);
        assert_eq!(out, [0.3, 0.0]);
    }

    #[test]
    fn mix_drops_the_oldest_samples_of_a_big_backlog() {
        // Reading 1 sample leaves MAX_BACKLOG + 9 queued, so the first 9 go.
        let mut samples = vec![0.0; MAX_BACKLOG + 10];
        samples[8] = 0.9; // last dropped sample
        samples[9] = 0.7; // first sample kept
        let mut srcs = [source(&samples)];
        let mut out = Vec::new();
        mix(1, &mut srcs, &mut out);
        assert_eq!(out, [0.7]);
        assert_eq!(srcs[0].occupied_len(), MAX_BACKLOG);
    }

    #[test]
    fn history_returns_the_latest_audio_oldest_first_after_wrapping() {
        let h = History::new();
        let len = HISTORY_SECS * RATE;
        let samples: Vec<f32> = (0..len + RATE).map(|i| i as f32).collect();
        h.push(&samples);
        let last = h.last(1);
        assert_eq!(last.len(), RATE);
        assert_eq!(last[0], len as f32);
        assert_eq!(last[RATE - 1], (len + RATE - 1) as f32);
        assert_eq!(h.newest(Duration::from_millis(50)), last[RATE - 800..]);
    }

    #[test]
    fn history_clear_forgets_audio() {
        let h = History::new();
        h.push(&[1.0; 10]);
        h.clear();
        assert!(h.last(1).iter().all(|&s| s == 0.0));
    }
}
