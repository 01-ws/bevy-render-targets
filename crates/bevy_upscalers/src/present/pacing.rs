//! When to present a frame.

use std::time::{Duration, Instant};

/// Spaces generated and rendered frames evenly.
///
/// A rendered frame and the frames generated before it become ready together, once per rendered
/// frame. The first goes out at once, the others wait their share of the time until the next set is
/// expected: the average time between the last sets, a little less for their jitter, so that the
/// last frame of a set is out before the next set is ready.
#[derive(Debug)]
pub(crate) struct Pacer {
    last: Option<Instant>,
    history: [f64; Self::HISTORY],
    count: usize,
}

impl Default for Pacer {
    fn default() -> Self {
        Self {
            last: None,
            history: [0.0; Self::HISTORY],
            count: 0,
        }
    }
}

impl Pacer {
    const HISTORY: usize = 10;
    /// Sets needed before spacing them: two make a guess, not an average.
    const ENOUGH: usize = 4;
    /// A pause this many times as long as the average is a hitch, and starts over.
    const HITCH: f64 = 2.5;
    /// A pause this long is a hitch however slow frames were: half a second for one frame, frames
    /// in between do not make that smooth.
    const LONGEST: f64 = 0.5;
    /// What the sleep may miss its target by, in seconds.
    const MARGIN: f64 = 0.000_2;
    /// How much of the standard deviation is taken off.
    const VARIANCE: f64 = 0.1;

    /// A set of `frames` frames became ready at `now`. How far apart to present them.
    pub fn ready(&mut self, now: Instant, frames: usize) -> Duration {
        let elapsed = self
            .last
            .replace(now)
            .map(|last| now.saturating_duration_since(last).as_secs_f64());
        if let Some(elapsed) = elapsed {
            // Slow frames are no hitch, as long as they are about as slow as the ones before.
            let hitch = elapsed > Self::LONGEST
                || self.mean().is_some_and(|mean| elapsed > mean * Self::HITCH);
            if hitch {
                self.count = 0;
            } else {
                self.history[self.count % Self::HISTORY] = elapsed;
                self.count += 1;
            }
        }
        let samples = self.samples();
        let Some(mean) = self.mean().filter(|_| frames >= 2) else {
            return Duration::ZERO;
        };
        let n = samples.len() as f64;
        let deviation = (samples.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / n).sqrt();
        let apart = mean / frames as f64 - deviation * Self::VARIANCE - Self::MARGIN;
        Duration::from_secs_f64(apart.max(0.0))
    }

    fn samples(&self) -> &[f64] {
        &self.history[..self.count.min(Self::HISTORY)]
    }

    /// The average time between sets, once there are enough of them.
    fn mean(&self) -> Option<f64> {
        let samples = self.samples();
        (samples.len() >= Self::ENOUGH).then(|| samples.iter().sum::<f64>() / samples.len() as f64)
    }
}

/// Sleeps until `deadline`, to within microseconds: sleeps short of it and spins the rest.
pub(crate) fn sleep_until(deadline: Instant) {
    const SPIN: Duration = Duration::from_micros(1500);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        } else if left > SPIN {
            std::thread::sleep(left - SPIN);
        } else {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(pacer: &mut Pacer, now: &mut Instant, ms: f64, frames: usize) -> Duration {
        *now += Duration::from_secs_f64(ms / 1000.0);
        pacer.ready(*now, frames)
    }

    #[test]
    fn steady_sets_are_split_evenly() {
        let (mut pacer, mut now) = (Pacer::default(), Instant::now());
        let mut apart = Duration::ZERO;
        for _ in 0..30 {
            apart = feed(&mut pacer, &mut now, 20.0, 2);
        }
        assert!(
            (apart.as_secs_f64() * 1000.0 - 10.0).abs() < 0.5,
            "{apart:?}"
        );
        for _ in 0..30 {
            apart = feed(&mut pacer, &mut now, 20.0, 4);
        }
        assert!(
            (apart.as_secs_f64() * 1000.0 - 5.0).abs() < 0.5,
            "{apart:?}"
        );
    }

    #[test]
    fn nothing_waits_before_there_is_an_average() {
        let (mut pacer, mut now) = (Pacer::default(), Instant::now());
        assert_eq!(pacer.ready(now, 2), Duration::ZERO);
        for _ in 0..Pacer::ENOUGH - 1 {
            assert_eq!(feed(&mut pacer, &mut now, 16.0, 2), Duration::ZERO);
        }
        assert!(feed(&mut pacer, &mut now, 16.0, 2) > Duration::ZERO);
    }

    #[test]
    fn a_single_frame_never_waits() {
        let (mut pacer, mut now) = (Pacer::default(), Instant::now());
        for _ in 0..20 {
            assert_eq!(feed(&mut pacer, &mut now, 16.0, 1), Duration::ZERO);
        }
    }

    #[test]
    fn a_hitch_starts_over() {
        let (mut pacer, mut now) = (Pacer::default(), Instant::now());
        for _ in 0..20 {
            feed(&mut pacer, &mut now, 16.0, 2);
        }
        assert_eq!(feed(&mut pacer, &mut now, 500.0, 2), Duration::ZERO);
        assert_eq!(feed(&mut pacer, &mut now, 16.0, 2), Duration::ZERO);
    }

    #[test]
    fn slow_frames_are_no_hitch() {
        // An integrated GPU: about 90 ms a frame, some well over 100 ms.
        let (mut pacer, mut now) = (Pacer::default(), Instant::now());
        let mut apart = Duration::ZERO;
        for n in 0..40 {
            apart = feed(&mut pacer, &mut now, [85.0, 90.0, 120.0, 88.0][n % 4], 2);
        }
        let ms = apart.as_secs_f64() * 1000.0;
        assert!((35.0..50.0).contains(&ms), "{ms}");
        // Still a hitch: a pause much longer than the frames around it.
        assert_eq!(feed(&mut pacer, &mut now, 400.0, 2), Duration::ZERO);
    }

    #[test]
    fn jitter_shortens_the_wait() {
        let (mut steady, mut shaky) = (Pacer::default(), Pacer::default());
        let (mut a, mut b) = (Instant::now(), Instant::now());
        let (mut even, mut uneven) = (Duration::ZERO, Duration::ZERO);
        for n in 0..40 {
            even = feed(&mut steady, &mut a, 16.0, 2);
            uneven = feed(&mut shaky, &mut b, if n % 2 == 0 { 8.0 } else { 24.0 }, 2);
        }
        assert!(uneven < even);
    }

    #[test]
    fn sleeping_hits_the_deadline() {
        let deadline = Instant::now() + Duration::from_millis(8);
        sleep_until(deadline);
        let late = Instant::now() - deadline;
        // Generous: the machine running this may be busy.
        assert!(late < Duration::from_millis(5), "{late:?}");
    }
}
