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

/// How much of the wait is spun rather than slept: what a sleep here misses the deadline by.
///
/// macOS coalesces timers: a thread that has not said its timers matter is woken tens of
/// milliseconds after its sleep was due - 40 ms measured for an 8 ms sleep on an idle Mac, and
/// neither the thread's QoS class nor running the process in the foreground changes that.
/// `wake_on_time` takes it away, but a
/// sleep is still no sharper than about 2 ms there, so the wait it is used for has to stop that
/// far short of the deadline. Elsewhere a sleep is good to well under a millisecond.
#[cfg(target_os = "macos")]
const SPIN: Duration = Duration::from_millis(3);
#[cfg(not(target_os = "macos"))]
const SPIN: Duration = Duration::from_micros(1500);

/// Sleeps until `deadline`, to within microseconds: sleeps short of it and spins the rest.
pub(crate) fn sleep_until(deadline: Instant) {
    wake_on_time();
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

/// Asks the system to wake this thread's sleeps when they are due.
///
/// A sleep is coalesced with the other timers of the machine unless its thread says the timing
/// matters: on macOS that is 20 to 60 ms late for an ordinary thread, however short the sleep,
/// which no spinning afterwards can undo - the frame is presented late. Setting the thread's
/// latency QoS policy explicitly is what changes that: measured on an A18 Pro Mac, an 8 ms sleep
/// overran by a median of ~30 ms without it and by at most ~2 ms with tier 5. It says when the
/// timers fire, not how the thread is scheduled: the priority is left alone.
#[cfg(target_os = "macos")]
fn wake_on_time() {
    use std::cell::Cell;
    thread_local! {
        /// The policy stays on the thread it was set on, so once each.
        static SET: Cell<bool> = const { Cell::new(false) };
    }
    if SET.replace(true) {
        return;
    }
    // `THREAD_LATENCY_QOS_POLICY` from `mach/thread_policy.h`; `LATENCY_QOS_TIER_5` from
    // `mach/task_policy.h`. The headers do not say which tier keeps timers tightest, so it was
    // measured: tier 0 wakes as late as setting no policy at all (an 8 ms sleep overran by a
    // median of ~44 ms), tier 5 by ~2 ms.
    const POLICY: i32 = 7;
    const TIER_5: i32 = (0xFF << 16) | 6;
    unsafe extern "C" {
        fn pthread_self() -> usize;
        fn pthread_mach_thread_np(thread: usize) -> u32;
        fn thread_policy_set(thread: u32, flavour: i32, policy: *mut i32, count: u32) -> i32;
    }
    let mut tier = TIER_5;
    // A thread the system will not hear the request from is no worse off than before.
    unsafe {
        let thread = pthread_mach_thread_np(pthread_self());
        thread_policy_set(thread, POLICY, &mut tier, 1);
    }
}

/// Nothing to ask for: elsewhere timers are not coalesced unless asked to be.
#[cfg(not(target_os = "macos"))]
fn wake_on_time() {}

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
