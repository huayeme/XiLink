//! One window per serial session, measured at the producer before display batching.
use crate::core::capture::CaptureDirection;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(setting!(stats.traffic_refresh_ms));
const WINDOW: Duration = Duration::from_secs(1);
const SAMPLES: usize = (WINDOW.as_millis() / STEP.as_millis()) as usize;
const _: () = assert!(WINDOW.as_millis().is_multiple_of(STEP.as_millis()));

#[derive(Clone, Copy, Default)]
struct Bucket {
    tick: u64,
    bytes: [u64; 2],
}

pub struct Traffic {
    opened: Instant,
    // Retain completed samples and the current, incomplete bucket.
    buckets: [Bucket; SAMPLES + 1],
    last: [Option<Instant>; 2],
}

#[derive(Clone, Copy)]
pub struct Sample {
    pub elapsed: Duration,
    pub rates: [u64; 2],
    pub next: Instant,
}

impl Traffic {
    pub fn new(opened: Instant) -> Self {
        Self {
            opened,
            buckets: [Bucket::default(); SAMPLES + 1],
            last: [None; 2],
        }
    }

    fn tick(&self, now: Instant) -> u64 {
        (now.duration_since(self.opened).as_millis() / STEP.as_millis()) as u64
    }

    pub fn record(&mut self, now: Instant, direction: CaptureDirection, bytes: usize) {
        let index = match direction {
            CaptureDirection::Rx => 0,
            CaptureDirection::Tx => 1,
        };
        // The previous sample may have expired between ticks.
        // A new packet must not make the old bytes visible again.
        if self.last[index].is_some_and(|last| now.duration_since(last) >= WINDOW) {
            for bucket in &mut self.buckets {
                bucket.bytes[index] = 0;
            }
        }
        self.last[index] = Some(now);
        let tick = self.tick(now);
        let index_in_window = (tick % self.buckets.len() as u64) as usize;
        let bucket = &mut self.buckets[index_in_window];
        if bucket.tick != tick {
            *bucket = Bucket {
                tick,
                bytes: [0; 2],
            };
        }
        bucket.bytes[index] += bytes as u64;
    }

    pub fn sample(&self, now: Instant) -> Sample {
        let elapsed = now.duration_since(self.opened);
        let tick = self.tick(now);
        let mut next = self.opened + Duration::from_millis((tick + 1) * STEP.as_millis() as u64);
        let mut rates = [0; 2];
        for bucket in &self.buckets {
            if (1..=SAMPLES as u64).contains(&tick.saturating_sub(bucket.tick)) {
                rates[0] += bucket.bytes[0];
                rates[1] += bucket.bytes[1];
            }
        }
        // Each direction expires independently, including between refresh ticks.
        for (rate, last) in rates.iter_mut().zip(self.last) {
            if let Some(last) = last {
                let expiry = last + WINDOW;
                if expiry <= now {
                    *rate = 0;
                } else if *rate != 0 {
                    next = next.min(expiry);
                }
            }
        }
        Sample {
            elapsed,
            rates,
            next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CaptureDirection::{Rx, Tx};

    #[test]
    fn rolling_second_has_half_second_steps_and_independent_idle_timeouts() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut traffic = Traffic::new(start);
        traffic.record(at(20), Rx, 20);
        traffic.record(at(499), Tx, 7);
        assert_eq!(traffic.sample(at(499)).rates, [0, 0]);
        traffic.record(at(500), Rx, 5);
        assert_eq!(traffic.sample(at(500)).rates, [20, 7]);
        assert_eq!(traffic.sample(at(999)).rates, [20, 7]);
        assert_eq!(traffic.sample(at(1000)).rates, [25, 7]);
        traffic.record(at(1200), Rx, 10);
        assert_eq!(traffic.sample(at(1400)).next, at(1499));
        assert_eq!(traffic.sample(at(1499)).rates, [25, 0]);
        assert_eq!(traffic.sample(at(1500)).rates, [15, 0]);
        assert_eq!(traffic.sample(at(2000)).rates, [10, 0]);
        assert_eq!(traffic.sample(at(2200)).rates, [0, 0]);
    }

    #[test]
    fn resuming_after_one_idle_second_does_not_restore_expired_bytes() {
        let start = Instant::now();
        let mut traffic = Traffic::new(start);
        traffic.record(start, Rx, 12);
        assert_eq!(traffic.sample(start + WINDOW).rates, [0, 0]);
        traffic.record(start + WINDOW + Duration::from_millis(5), Rx, 3);
        assert_eq!(
            traffic
                .sample(start + WINDOW + Duration::from_millis(6))
                .rates,
            [0, 0]
        );
        assert_eq!(traffic.sample(start + WINDOW + STEP).rates, [3, 0]);
    }

    #[test]
    fn traffic_memory_is_bounded_and_late_frames_cannot_replay_old_bytes() {
        let start = Instant::now();
        let mut traffic = Traffic::new(start);
        for _ in 0..100_000 {
            traffic.record(start, Rx, 1024);
        }
        assert_eq!(traffic.buckets.len(), 3);
        assert_eq!(traffic.sample(start + STEP).rates, [102_400_000, 0]);
        let later = start + Duration::from_secs(100_000);
        traffic.record(later, Tx, 19);
        let sample = traffic.sample(later + STEP);
        assert_eq!(sample.rates, [0, 19]);
        assert_eq!(sample.elapsed.as_secs(), 100_000);
    }
}
