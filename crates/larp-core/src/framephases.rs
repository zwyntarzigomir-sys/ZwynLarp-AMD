//! Exclusive, per-thread wall time for the frame log. Background scopes
//! also feed process-wide totals, which can overlap across threads.

use std::cell::Cell;
use std::fmt::{self, Display, Formatter};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Phase {
    Present, SubmitLock, RelayWait, DrawBind, Barriers, Pso, Xmem, Audio, SubmitWork, GpuWait,
    FrameWait, TitleSleep, QueueRelease, SwapPresent, FrameGen, QueueExecute,
    WaitOne, WaitMany, Poll, Critical, Input, Tasks, Storage, CommandList,
}

const NAMES: [&str; 24] = [
    "present", "submit_lock", "relay_wait", "draw_bind", "barriers",
    "pso", "xmem", "audio", "submit_work", "gpu_wait",
    "frame_wait", "title_sleep", "queue_release", "swap_present", "frame_gen", "queue_execute",
    "wait_one", "wait_many", "poll", "critical", "input", "tasks", "storage", "command_list",
];
const COUNT: usize = NAMES.len();
// Workers normally write to different cache lines. A collision only
// shares a counter. Sampling still collects short-lived threads.
const SHARDS: usize = 64;
#[repr(align(128))]
struct Bucket([AtomicU64; COUNT]);
static TOTAL: [Bucket; SHARDS] = [const { Bucket([const { AtomicU64::new(0) }; COUNT]) }; SHARDS];
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct State {
    bucket: Cell<Option<&'static Bucket>>,
    active: Cell<Option<(Phase, Instant)>>,
    local: [Cell<u64>; COUNT],
}

thread_local! {
    static STATE: State = const { State {
        bucket: Cell::new(None),
        active: Cell::new(None),
        local: [const { Cell::new(0) }; COUNT],
    } };
}

#[inline]
fn charge(state: &State, phase: Phase, start: Instant, now: Instant) {
    let n = (now - start).as_nanos() as u64;
    let i = phase as usize;
    let local = &state.local[i];
    local.set(local.get() + n);
    let bucket = state.bucket.get().unwrap_or_else(|| {
        let b = &TOTAL[NEXT.fetch_add(1, Relaxed) % SHARDS];
        state.bucket.set(Some(b));
        b
    });
    bucket.0[i].fetch_add(n, Relaxed);
}

#[must_use]
pub struct Scope {
    previous: Option<Phase>,
    active: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

#[inline]
pub fn enter(phase: Phase) -> Scope {
    STATE.with(|state| {
        let current = state.active.get();
        let active = !current.is_some_and(|(old, _)| old == phase);
        if active {
            let now = Instant::now();
            if let Some((old, since)) = current {
                charge(state, old, since, now);
            }
            state.active.set(Some((phase, now)));
        }
        Scope { previous: current.map(|(old, _)| old), active, _thread: std::marker::PhantomData }
    })
}

impl Drop for Scope {
    #[inline]
    fn drop(&mut self) {
        if self.active {
            STATE.with(|state| {
                let now = Instant::now();
                if let Some((phase, since)) = state.active.get() {
                    charge(state, phase, since, now);
                }
                state.active.set(self.previous.map(|phase| (phase, now)));
            });
        }
    }
}

/// Read this thread's exclusive counters without draining the frame log.
/// Include the open phase up to this instant. Only subtract snapshots
/// from the same thread, within a sampling interval.
#[derive(Clone, Copy, Default)]
pub struct Snapshot([u64; COUNT]);

pub fn snapshot() -> Snapshot {
    STATE.with(|state| {
        let mut value = std::array::from_fn(|i| state.local[i].get());
        if let Some((phase, since)) = state.active.get() {
            value[phase as usize] += since.elapsed().as_nanos() as u64;
        }
        Snapshot(value)
    })
}

impl Snapshot {
    pub fn since(self, previous: Self) -> Option<Self> {
        let mut delta = self;
        for (v, old) in delta.0.iter_mut().zip(previous.0) {
            *v = v.checked_sub(old)?;
        }
        Some(delta)
    }

    pub fn merge(&mut self, other: Self) {
        for (sum, ns) in self.0.iter_mut().zip(other.0) {
            *sum += ns;
        }
    }

    pub fn measured_ms(self) -> f64 {
        self.0.iter().sum::<u64>() as f64 / 1_000_000.
    }

    /// Largest exclusive wall-time phase, including gaps outside scopes.
    pub fn dominant(self, elapsed_ms: f64) -> (&'static str, f64) {
        let mut best = ("unscoped", (elapsed_ms - self.measured_ms()).max(0.));
        for (name, ns) in NAMES.into_iter().zip(self.0) {
            let ms = ns as f64 / 1_000_000.;
            if ms > best.1 {
                best = (name, ms);
            }
        }
        best
    }

    pub fn milliseconds(self) -> Times {
        Times(self.0, 1_000_000.)
    }
}

#[test]
fn snapshots_include_open_phase_without_draining_counters() {
    let mut initial = Snapshot::default();
    initial.0[0] = 1;
    assert!(Snapshot::default().since(initial).is_none());
    STATE.with(|s| {
        let saved = s.active.replace(Some((Phase::WaitOne, Instant::now() - Duration::from_millis(3))));
        let before = s.local[Phase::WaitOne as usize].get();
        let a = snapshot();
        let b = snapshot();
        s.active.set(saved);
        assert!(a.0[Phase::WaitOne as usize] >= before + 3_000_000);
        assert!(b.since(a).is_some());
        assert_eq!(s.local[Phase::WaitOne as usize].get(), before);
    });
}

pub struct Sample {
    pub wall: Times,
    pub threads: Times,
    pub other_ms: f64,
    pub frame_ms: f64,
}

pub struct Times([u64; COUNT], f64);

impl Display for Times {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (i, (name, ns)) in NAMES.into_iter().zip(self.0).enumerate() {
            if i != 0 {
                f.write_str(" ")?;
            }
            write!(f, "{name}={:.2}", ns as f64 / self.1)?;
        }
        Ok(())
    }
}

/// Call on the thread issuing Present. The remainder includes title work,
/// scheduling, and waits outside the timed scopes. Worker totals can overlap.
pub fn sample(elapsed: Duration, frames: u32) -> Sample {
    let local = STATE.with(|state| {
        if let Some((phase, since)) = state.active.get() {
            let now = Instant::now();
            charge(state, phase, since, now);
            state.active.set(Some((phase, now)));
        }
        std::array::from_fn(|i| state.local[i].replace(0))
    });
    let mut total = [0u64; COUNT];
    for bucket in &TOTAL {
        for (sum, counter) in total.iter_mut().zip(&bucket.0) {
            *sum += counter.swap(0, Relaxed);
        }
    }
    let scale = f64::from(frames.max(1)) * 1_000_000.0;
    let ns = elapsed.as_nanos() as u64;
    Sample {
        wall: Times(local, scale),
        threads: Times(total, scale),
        other_ms: ns.saturating_sub(local.iter().sum()) as f64 / scale,
        frame_ms: ns as f64 / scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_totals_survive_thread_exit_and_reset_once() {
        let _ = sample(Duration::ZERO, 0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let start = Instant::now();
                    STATE.with(|state| charge(state, Phase::QueueRelease, start, start + Duration::from_millis(2)));
                });
            }
        });
        let measured = sample(Duration::from_millis(10), 2);
        let i = Phase::QueueRelease as usize;
        assert_eq!(measured.threads.0[i], 8_000_000);
        assert_eq!(measured.wall.0[i], 0);
        assert_eq!(sample(Duration::ZERO, 0).threads.0[i], 0);
    }
}
