//! How many threads the publishing work runs on: the texture encoder and the
//! seal's compressor, the heaviest of it. A quarter of the cores (at least
//! two) unless the publisher asks for more (`brt-pack --threads <n|all>`), so
//! a publication left running does not take the machine.

use std::sync::atomic::{AtomicUsize, Ordering};

static SET: AtomicUsize = AtomicUsize::new(0);

/// The cores this machine has.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get())
}

/// Sets the threads the publishing work runs on; 0 goes back to a quarter of
/// the cores.
pub fn set(threads: usize) {
    SET.store(threads, Ordering::Relaxed);
}

/// The threads the publishing work runs on.
pub fn get() -> usize {
    match SET.load(Ordering::Relaxed) {
        0 => (cores() / 4).max(2),
        threads => threads,
    }
}

/// `<n>` or `all`, as `--threads` takes it.
pub fn parse(value: &str) -> Option<usize> {
    if value.eq_ignore_ascii_case("all") {
        return Some(cores());
    }
    value.parse().ok().filter(|threads: &usize| *threads > 0)
}
