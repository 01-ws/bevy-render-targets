//! Building upscalers and generators without holding up the renderer.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use crate::FrameGenError;

/// Something being built, or just built.
///
/// FSR compiles a dozen compute pipelines: a few hundred milliseconds on Vulkan, seconds with DXC on
/// DirectX 12. That happens on a thread of its own; the picture goes on without until it is done.
pub(crate) enum Building<T> {
    Thread(Receiver<Result<T, FrameGenError>>),
    Done(Option<Result<T, FrameGenError>>),
}

impl<T: Send + 'static> Building<T> {
    pub fn on_thread(build: impl FnOnce() -> Result<T, FrameGenError> + Send + 'static) -> Self {
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("framegen build".into())
            .spawn(move || {
                // Nobody waits for it any more if it was dropped meanwhile.
                let _ = sender.send(build());
            });
        match spawned {
            Ok(_) => Self::Thread(receiver),
            Err(error) => Self::Done(Some(Err(FrameGenError::Build(error.to_string())))),
        }
    }

    /// What was built, once.
    pub fn take(&mut self) -> Option<Result<T, FrameGenError>> {
        match self {
            Self::Done(result) => result.take(),
            Self::Thread(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(FrameGenError::Build("the thread panicked".into())))
                }
            },
        }
    }
}

/// One build at a time, of what was wanted last.
///
/// A build on a thread cannot be stopped. Dropped for a newer wish, it went on all the same, and
/// browsing settings started one after another, each compiling its pipelines and holding its
/// textures until done, side by side. Here a newer wish waits for the build that runs; what that
/// built is let go of unless it is still wanted, and then the newest wish is built.
pub(crate) struct OneBuild<K, T> {
    /// Behind a mutex for `Sync`, which a receiver is not; only ever locked through `&mut`.
    building: Option<(K, Mutex<Building<T>>)>,
}

impl<K, T> Default for OneBuild<K, T> {
    fn default() -> Self {
        Self { building: None }
    }
}

/// What became of a build.
pub(crate) enum Poll<T> {
    /// Nothing is being built: another build may start.
    Idle,
    /// A build runs, of what is wanted or of something else.
    Busy,
    /// What is wanted was built, or could not be.
    Done(Result<T, FrameGenError>),
}

impl<K: PartialEq, T: Send + 'static> OneBuild<K, T> {
    /// Takes what was built for `wanted`. Anything else that was built is dropped here.
    pub fn poll(&mut self, wanted: &K) -> Poll<T> {
        let Some((built, building)) = &mut self.building else {
            return Poll::Idle;
        };
        let Some(result) = building.get_mut().unwrap_or_else(|e| e.into_inner()).take() else {
            return Poll::Busy;
        };
        let done = (built == wanted).then_some(result);
        self.building = None;
        done.map_or(Poll::Idle, Poll::Done)
    }

    /// Starts building `key`; only when [`Self::poll`] said [`Poll::Idle`].
    pub fn start(&mut self, key: K, building: Building<T>) {
        debug_assert!(self.building.is_none(), "one build at a time");
        self.building = Some((key, Mutex::new(building)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait<T: Send + 'static>(building: &mut Building<T>) -> Result<T, FrameGenError> {
        let start = Instant::now();
        loop {
            if let Some(result) = building.take() {
                return result;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_result_arrives() {
        assert_eq!(wait(&mut Building::on_thread(|| Ok(7))).unwrap(), 7);
    }

    #[test]
    fn a_panic_is_an_error() {
        let mut building = Building::<()>::on_thread(|| panic!("on purpose"));
        assert!(wait(&mut building).is_err());
    }

    /// Wishes that change while a build runs start no second build: the one that runs is waited
    /// for and thrown away, then the newest wish is built.
    #[test]
    fn one_build_at_a_time_of_the_newest_wish() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc::Sender;

        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        // A build that runs until it is let go.
        let build = |key: u32| -> (Building<u32>, Sender<()>) {
            let (go, wait) = channel::<()>();
            let (running, most) = (running.clone(), most.clone());
            let building = Building::on_thread(move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                let _ = wait.recv();
                running.fetch_sub(1, Ordering::SeqCst);
                Ok(key)
            });
            (building, go)
        };
        let poll_until = |builds: &mut OneBuild<u32, u32>, wanted: u32| {
            let start = Instant::now();
            loop {
                match builds.poll(&wanted) {
                    Poll::Busy => {}
                    poll => return poll,
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
        };

        let mut builds = OneBuild::default();
        assert!(matches!(builds.poll(&1), Poll::Idle));
        let (building, finish_first) = build(1);
        builds.start(1, building);
        // Wished for something else, twice, while 1 builds: nothing new starts.
        for wanted in [2, 3, 3, 3] {
            assert!(matches!(builds.poll(&wanted), Poll::Busy));
        }
        finish_first.send(()).unwrap();
        // 1 is done and no longer wanted: dropped, and there is room for 3.
        assert!(matches!(poll_until(&mut builds, 3), Poll::Idle));
        let (building, finish_third) = build(3);
        builds.start(3, building);
        finish_third.send(()).unwrap();
        assert!(matches!(poll_until(&mut builds, 3), Poll::Done(Ok(3))));
        assert!(matches!(builds.poll(&3), Poll::Idle));
        assert_eq!(most.load(Ordering::SeqCst), 1);
        // A build that is done at once is taken at once.
        builds.start(4, Building::Done(Some(Ok(4))));
        assert!(matches!(builds.poll(&4), Poll::Done(Ok(4))));
    }
}
