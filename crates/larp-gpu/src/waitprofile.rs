//! Relate a presenter's waits to the observed signalling thread. Signals
//! are hints, not proof of a dependency. The sender's interval can overlap
//! other work and is never added to the presenter's wall clock.
use super::{NEXT_WAIT, SignalSource};
use crate::host::{PresentCpu, QueuePoint, sampled_queues};
use larp_core::framephases::{Snapshot, snapshot};
use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

type Queues = Option<[QueuePoint; 2]>;
const GENERATION: u64 = !0u64 << 35;
const MAX_GAP: Duration = Duration::from_secs(10);
const SLOTS: usize = 8;

// Second-hop work. Time a worker between matching signals, never add its
// CPU time to the producer's waits. Fixed bounds keep a recycled handle
// or a burst of short-lived workers from growing the log indefinitely.
const WORKERS: usize = 16;
const OBJECTS: usize = 32;

#[derive(Default)]
struct Worker {
    tid: u32,
    observed: u32,
    wakes: u32,
    wait_ms: f64,
    peak_ms: f64,
    span: Span,
}

#[derive(Default)]
struct Object {
    handle: usize,
    waits: u32,
    timeouts: u32,
    unattributed: u32,
    ms: f64,
    peak: f64,
    peak_tid: u32,
    peak_source: usize,
}

#[derive(Default)]
struct Pool {
    workers: [Worker; WORKERS],
    objects: [Object; OBJECTS],
    overflow: u64,
}

impl Pool {
    fn worker(&mut self, tid: u32) -> Option<&mut Worker> {
        if tid == 0 {
            return None;
        }
        let row = self.workers.iter_mut().find(|r| r.tid == tid || r.tid == 0);
        if let Some(row) = row {
            row.tid = tid;
            Some(row)
        } else {
            self.overflow += 1;
            None
        }
    }

    fn observed(&mut self, tid: u32, span: Option<Span>) {
        if let Some(row) = self.worker(tid) {
            row.observed += 1;
            if let Some(s) = span {
                row.span.merge(s);
            }
        }
    }

    fn waited(&mut self, wait: Inner) {
        if let Some(row) = self.worker(wait.tid) {
            row.wakes += 1;
            row.wait_ms += wait.ms;
            row.peak_ms = row.peak_ms.max(wait.ms);
        }
        if wait.handle == 0 {
            return;
        }
        let Some(o) = self
            .objects
            .iter_mut()
            .find(|o| o.handle == wait.handle || o.handle == 0)
        else {
            self.overflow += 1;
            return;
        };
        o.handle = wait.handle;
        o.waits += 1;
        o.timeouts += u32::from(wait.result == 258);
        o.unattributed += u32::from(wait.tid == 0);
        o.ms += wait.ms;
        if wait.ms >= o.peak {
            o.peak = wait.ms;
            o.peak_tid = wait.tid;
            o.peak_source = wait.source;
        }
    }
}

static POOL: Mutex<Option<Box<Pool>>> = Mutex::new(None);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static WORKER_STAMP: Cell<Option<Stamp>> = const { Cell::new(None) };
    static WORKER_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[inline]
pub fn observing_worker() -> bool {
    WORKER_UNTIL.get().is_some_and(|at| at.elapsed() <= MAX_GAP)
}

#[derive(Clone, Copy)]
struct WorkerInterval {
    ms: f64,
    dominant: (&'static str, f64),
}

// Separate from the coarser CPU sampling cadence. Only observed signals
// advance this clock. Never wait for the reader or reuse another edge.
thread_local! {
    static LAST_EDGE: Cell<Option<(Instant, Snapshot)>> = const { Cell::new(None) };
}
static EDGE: Mutex<Option<(u64, WorkerInterval)>> = Mutex::new(None);

fn record_worker(tid: u32, tagged: u64) {
    let at = Instant::now();
    WORKER_UNTIL.set(Some(at));
    let phases = snapshot();
    if let Some((previous, counters)) = LAST_EDGE.replace(Some((at, phases)))
        && at.duration_since(previous) <= MAX_GAP
        && let Some(delta) = phases.since(counters)
        && let Ok(mut edge) = EDGE.try_lock()
    {
        let ms = at.duration_since(previous).as_secs_f64() * 1000.;
        *edge = Some((tagged, WorkerInterval { ms, dominant: delta.dominant(ms) }));
    }
    let mut last = WORKER_STAMP.take();
    // CPU counters have limited resolution. Sample at most every 25 ms
    // per worker and keep signal counts separately from sampled spans.
    let mut span = None;
    if last.is_none_or(|s| at.duration_since(s.at) >= Duration::from_millis(25)) {
        let now = Stamp {
            at,
            cpu: PresentCpu::read(),
            phases,
        };
        span = last.and_then(|s| Span::between(s, now, Inner::default()));
        last = Some(now);
    }
    WORKER_STAMP.set(last);
    record_pool(|p| p.observed(tid, span));
}

fn record_pool(f: impl FnOnce(&mut Pool)) {
    if let Ok(mut pool) = POOL.try_lock() {
        if let Some(p) = pool.as_mut() {
            f(p);
            return;
        }
    }
    SKIPPED.fetch_add(1, Relaxed);
}

fn report_workers() {
    let next = Box::<Pool>::default();
    let old = POOL.lock().unwrap_or_else(|e| e.into_inner()).replace(next);
    let Some(mut pool) = old else { return };
    let skipped = SKIPPED.swap(0, Relaxed);
    tracing::info!(
        "worker coverage skipped={skipped} overflow={}",
        pool.overflow
    );
    pool.objects.sort_unstable_by(|a, b| b.ms.total_cmp(&a.ms));
    for o in pool.objects.iter().take(5).filter(|o| o.waits > 0) {
        tracing::info!(
            "worker object handle={:#x} waits={} wait_ms={:.3} unknown={} timeouts={} peak_ms={:.3} peak_tid={} peak_source={}",
            o.handle,
            o.waits,
            o.ms,
            o.unattributed,
            o.timeouts,
            o.peak,
            o.peak_tid,
            source_name(o.peak_source)
        );
    }
    pool.workers
        .sort_unstable_by(|a, b| b.wait_ms.total_cmp(&a.wait_ms));
    for w in pool.workers.iter().filter(|w| w.tid != 0) {
        let s = w.span;
        tracing::info!(
            "worker activity tid={} signals={} wakes={} wait_ms={:.3} peak_ms={:.3} span_ms={:.2} cpu_coverage_ms={:.2} cpu_ms={:.2} off_cpu_est_ms={:.2} unscoped_ms={:.2} phases_ms {}",
            w.tid,
            w.observed,
            w.wakes,
            w.wait_ms,
            w.peak_ms,
            s.ms,
            s.cpu_ms_covered,
            s.user + s.kernel,
            (s.cpu_ms_covered - s.user - s.kernel).max(0.),
            (s.ms - s.phases.measured_ms()).max(0.),
            s.phases.milliseconds()
        );
    }
}

#[test]
fn worker_signals_and_waits_are_counted_separately() {
    let mut pool = Pool::default();
    pool.observed(4, None);
    pool.observed(
        5,
        Some(Span {
            ms: 40.,
            ..Default::default()
        }),
    );
    for (tid, ms, result) in [(4, 3., 0), (5, 9., 0), (0, 1., 258)] {
        pool.waited(Inner {
            tid,
            handle: 10,
            ms,
            result,
            ..Default::default()
        });
    }
    assert_eq!(pool.workers[0].wait_ms, 3.);
    assert_eq!(
        (pool.workers[1].wait_ms, pool.workers[1].span.ms),
        (9., 40.)
    );
    let o = &pool.objects[0];
    assert_eq!(
        (o.ms, o.waits, o.peak_tid, o.timeouts, o.unattributed),
        (13., 3, 5, 1, 1)
    );
    for tid in 6..=20 {
        pool.observed(tid, None);
    }
    assert_eq!(pool.overflow, 1);
}

#[derive(Clone, Copy)]
struct Stamp {
    at: Instant,
    cpu: Option<PresentCpu>,
    phases: Snapshot,
}

#[derive(Default, Clone, Copy)]
struct Inner {
    worker: Option<WorkerInterval>,
    handle: usize,
    ms: f64,
    source: usize,
    tid: u32,
    fence_hint: bool,
    result: u32,
}

#[derive(Default, Clone, Copy)]
struct Span {
    ms: f64,
    phases: Snapshot,
    user: f64,
    kernel: f64,
    cpu_ms_covered: f64,
    inner: Inner,
}

impl Span {
    fn between(old: Stamp, new: Stamp, inner: Inner) -> Option<Self> {
        let gap = new.at.checked_duration_since(old.at)?;
        if gap > MAX_GAP {
            return None;
        }
        let ms = gap.as_secs_f64() * 1000.;
        let cpu = new.cpu.zip(old.cpu).and_then(|(n, o)| n.delta(o, 1));
        let (user, kernel) = cpu.unwrap_or_default();
        Some(Self {
            ms,
            phases: new.phases.since(old.phases)?,
            user,
            kernel,
            cpu_ms_covered: if cpu.is_some() { ms } else { 0. },
            inner,
        })
    }

    fn merge(&mut self, other: Self) {
        self.ms += other.ms;
        self.phases.merge(other.phases);
        self.user += other.user;
        self.kernel += other.kernel;
        self.cpu_ms_covered += other.cpu_ms_covered;
        if other.inner.ms > self.inner.ms {
            self.inner = other.inner;
        }
    }
}

struct Packet {
    token: u64,
    at: Instant,
    span: Option<Span>,
}

// Never block a producer on the logger. Ignore packets from a different
// wait, even when Windows has recycled the same handle.
#[cfg(test)]
pub(super) static TEST_LOCK: Mutex<()> = Mutex::new(());
static MAIL: Mutex<Option<Packet>> = Mutex::new(None);
static INNER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static MONITOR: Cell<bool> = const { Cell::new(false) };
    static PREVIOUS: Cell<Option<Stamp>> = const { Cell::new(None) };
    static LONGEST: Cell<Inner> = Cell::new(Inner::default());
    static BEFORE: Cell<Queues> = const { Cell::new(None) };
    static LOG: RefCell<Window> = RefCell::new(Window::default());
}

#[inline]
pub fn tracking() -> bool {
    if !MONITOR.get() {
        return false;
    }
    let active = PREVIOUS.with(|p| p.get().is_some_and(|s| s.at.elapsed() <= MAX_GAP));
    if !active {
        MONITOR.set(false);
    }
    active
}

pub(super) fn signal(token: u64) {
    MONITOR.set(true);
    let current = Stamp {
        at: Instant::now(),
        cpu: PresentCpu::read(),
        phases: snapshot(),
    };
    let inner = LONGEST.replace(Inner::default());
    let span = PREVIOUS
        .replace(Some(current))
        .and_then(|old| Span::between(old, current, inner));
    if let Ok(mut mail) = MAIL.try_lock() {
        *mail = Some(Packet {
            token,
            span,
            at: Instant::now(),
        });
    }
}

pub(super) fn begin() {
    BEFORE.set(sampled_queues());
}

// One additional wait edge, only for a known producer. Competing waiters
// still have phase timing, but no second-hop attribution.
pub struct InnerWatch {
    token: u64,
    handle: usize,
    start: Instant,
    fence_hint: bool,
}

pub fn inner_begin(handle: usize) -> InnerWatch {
    let eligible = handle != 0 && handle <= u32::MAX as usize;
    let candidate = (NEXT_WAIT.fetch_add(1, Relaxed) << 35) | handle as u64;
    let token = if eligible
        && INNER
            .compare_exchange(0, candidate, Relaxed, Relaxed)
            .is_ok()
    {
        candidate
    } else {
        0
    };
    InnerWatch {
        token,
        handle,
        start: Instant::now(),
        fence_hint: eligible && super::event_slot(handle).load(Relaxed) == handle,
    }
}

#[inline]
pub(super) fn inner_signal(handle: usize, source: SignalSource) {
    let token = INNER.load(Relaxed);
    if token == 0 || token as u32 as usize != handle || (token >> 32) & 7 != 0 {
        return;
    }
    let tid = crate::host::thread_id();
    let tagged = (token & GENERATION) | ((source as u64) << 32) | u64::from(tid);
    if INNER
        .compare_exchange(token, tagged, Relaxed, Relaxed)
        .is_ok()
    {
        record_worker(tid, tagged);
    }
}

fn decode(token: u64, tagged: u64, result: u32) -> (usize, u32) {
    let source = ((tagged >> 32) & 7) as usize;
    if token != 0 && result == 0 && (token ^ tagged) & GENERATION == 0 && (1..=4).contains(&source)
    {
        (source, tagged as u32)
    } else {
        (0, 0)
    }
}

impl InnerWatch {
    pub fn finish(self, result: u32) {
        let ms = self.start.elapsed().as_secs_f64() * 1000.;
        let tagged = if self.token != 0 {
            INNER.swap(0, Relaxed)
        } else {
            0
        };
        let (source, tid) = decode(self.token, tagged, result);
        let worker = if tid != 0 {
            EDGE.try_lock().ok().and_then(|mut edge| {
                edge.take_if(|(id, _)| *id == tagged).map(|(_, sample)| sample)
            })
        } else {
            None
        };
        let inner = Inner {
            worker,
            ms,
            source,
            tid,
            handle: self.handle,
            result,
            fence_hint: self.fence_hint,
        };
        record_pool(|p| p.waited(inner));
        LONGEST.with(|peak| {
            if ms > peak.get().ms {
                peak.set(inner);
            }
        });
    }
}

#[derive(Default, Clone, Copy)]
struct Edge {
    samples: u64,
    busy: u64,
    idle: u64,
    progressed: u64,
    sent: u64,
    done: u64,
    busy_ms: f64,
    idle_ms: f64,
    static_ms: f64,
}

impl Edge {
    fn add(&mut self, before: QueuePoint, after: QueuePoint, ms: f64) {
        let Some((depth, _)) = before.backlog().zip(after.backlog()) else {
            return;
        };
        let Some(sent) = after.sent.checked_sub(before.sent) else {
            return;
        };
        let Some(done) = after.done.checked_sub(before.done) else {
            return;
        };
        self.samples += 1;
        self.sent += sent;
        self.done += done;
        self.progressed += u64::from(done != 0);
        if depth > 0 {
            self.busy += 1;
            self.busy_ms += ms;
            if done == 0 {
                self.static_ms += ms;
            }
        } else {
            self.idle += 1;
            self.idle_ms += ms;
        }
    }

    fn report(&self, queue: &str) {
        tracing::info!(
            "wait queue={queue} sampled={} pending_at_start={} empty_at_start={} advanced={} sent_delta={} done_delta={} pending_start_ms={:.2} empty_start_ms={:.2} pending_no_completion_ms={:.2}",
            self.samples,
            self.busy,
            self.idle,
            self.progressed,
            self.sent,
            self.done,
            self.busy_ms,
            self.idle_ms,
            self.static_ms
        );
    }
}

#[derive(Default, Clone, Copy)]
struct Producer {
    tid: u32,
    signals: u32,
    wait_ms: f64,
    packets: u32,
    wake_ms: f64,
    covered: u32,
    span: Span,
}

#[derive(Default, Clone, Copy)]
struct Peak {
    frame: u64,
    ms: f64,
    handle: usize,
    tid: u32,
    source: usize,
    result: u32,
    wake: Option<f64>,
    before: Queues,
    after: Queues,
    span: Option<Span>,
}

#[derive(Default, Clone, Copy)]
struct SlowFrame {
    id: u64,
    ms: f64,
    draws: u64,
    phases: Snapshot,
    wait: Peak,
    output: Option<u32>,
    xess: bool,
}

#[derive(Default)]
struct Window {
    producers: [Producer; SLOTS],
    extra: u32,
    missed: u32,
    edges: [Edge; 2],
    counts: [u32; 5],
    peak: Peak,
    current: Peak,
    worst: SlowFrame,
    prior: Option<(Snapshot, u64)>,
    output: Option<u32>,
    xess: bool,
}

impl Window {
    fn record(&mut self, wait: Peak) {
        let bin = [1., 5., 16.67, 33.33].partition_point(|&cut| wait.ms >= cut);
        self.counts[bin] += 1;
        if let Some((before, after)) = wait.before.zip(wait.after) {
            for (i, edge) in self.edges.iter_mut().enumerate() {
                edge.add(before[i], after[i], wait.ms);
            }
        }
        if wait.ms > self.current.ms {
            self.current = wait;
        }
        if wait.ms > self.peak.ms {
            self.peak = wait;
        }
        if wait.tid == 0 {
            return;
        }
        if wait.wake.is_none() {
            self.missed += 1;
        }
        let Some(p) = self
            .producers
            .iter_mut()
            .find(|p| p.tid == wait.tid || p.tid == 0)
        else {
            self.extra += 1;
            return;
        };
        p.tid = wait.tid;
        p.signals += 1;
        p.wait_ms += wait.ms;
        if let Some(wake) = wait.wake {
            p.packets += 1;
            p.wake_ms += wake;
        }
        if let Some(span) = wait.span {
            p.covered += 1;
            p.span.merge(span);
        }
    }
}

pub(super) fn receive(
    token: u64,
    handle: usize,
    result: u32,
    elapsed: Duration,
    source: usize,
    tid: u32,
) {
    let end = Instant::now();
    let packet = if tid == 0 {
        None
    } else {
        MAIL.try_lock().ok().and_then(|mut m| {
            if m.as_ref().is_some_and(|p| p.token == token) {
                m.take()
            } else {
                None
            }
        })
    };
    let wait = Peak {
        frame: crate::frame::current(),
        ms: elapsed.as_secs_f64() * 1000.,
        handle,
        result,
        tid,
        source,
        before: BEFORE.take(),
        after: sampled_queues(),
        wake: packet
            .as_ref()
            .and_then(|p| end.checked_duration_since(p.at))
            .map(|d| d.as_secs_f64() * 1000.),
        span: packet.and_then(|p| p.span),
    };
    LOG.with_borrow_mut(|window| window.record(wait));
}

pub(crate) fn reset() {
    let pool = Box::<Pool>::default();
    *POOL.lock().unwrap_or_else(|e| e.into_inner()) = Some(pool);
    SKIPPED.store(0, Relaxed);
    LOG.with_borrow_mut(|w| *w = Window::default());
}

pub(crate) fn output(shown: Option<u32>, enabled: bool) {
    LOG.with_borrow_mut(|w| {
        w.output = shown;
        w.xess = enabled;
    });
}

pub(crate) fn frame(interval: Duration) {
    LOG.with_borrow_mut(|w| {
        let now = snapshot();
        let draws = crate::draw::drawn();
        let prev = w.prior.replace((now, draws));
        let wait = std::mem::take(&mut w.current);
        let output = w.output.take();
        let xess = std::mem::take(&mut w.xess);
        let Some((old, previous)) = prev else { return };
        let ms = interval.as_secs_f64() * 1000.;
        if ms > w.worst.ms {
            if let Some(phases) = now.since(old) {
                w.worst = SlowFrame {
                    id: crate::frame::current(),
                    ms,
                    draws: draws.saturating_sub(previous),
                    phases,
                    wait,
                    output,
                    xess,
                };
            }
        }
    });
}

fn source_name(i: usize) -> &'static str {
    ["unknown", "event", "semaphore", "fence", "audio"]
        .get(i)
        .copied()
        .unwrap_or("unknown")
}

fn depths(points: Queues) -> [i64; 2] {
    points
        .map(|pair| pair.map(|q| q.backlog().map_or(-1, |x| x as i64)))
        .unwrap_or([-1; 2])
}

fn describe_inner(tid: u32, inner: Inner) {
    if inner.ms == 0. {
        return;
    }
    let name = if inner.tid == 0 {
        String::new()
    } else {
        crate::stall::name_of(inner.tid)
    };
    tracing::info!(
        "producer longest_inner_wait tid={tid} handle={:#x} ms={:.3} result={} fence_hint={} source={} next_tid={} next_name={:?}",
        inner.handle,
        inner.ms,
        inner.result,
        inner.fence_hint,
        source_name(inner.source),
        inner.tid,
        name
    );
}

fn describe_peak(key: &str, p: Peak) {
    if p.ms == 0. {
        return;
    }
    let [g0, c0] = depths(p.before);
    let [g1, c1] = depths(p.after);
    tracing::info!(
        "wait peak context={key} frame={} wait_ms={:.3} handle={:#x} result={} source={} sender_tid={} signal_to_return_est_ms={:.3} graphics_before={g0} graphics_after={g1} compute_before={c0} compute_after={c1}",
        p.frame,
        p.ms,
        p.handle,
        p.result,
        source_name(p.source),
        p.tid,
        p.wake.unwrap_or(-1.)
    );
    if let Some(s) = p.span {
        tracing::info!(
            "producer preceding_signal context={key} tid={} span_ms={:.3} unscoped_ms={:.3} cpu_coverage_ms={:.3} user_ms={:.3} kernel_ms={:.3} off_cpu_est_ms={:.3} phases_ms {}",
            p.tid,
            s.ms,
            (s.ms - s.phases.measured_ms()).max(0.),
            s.cpu_ms_covered,
            s.user,
            s.kernel,
            (s.cpu_ms_covered - s.user - s.kernel).max(0.),
            s.phases.milliseconds()
        );
        describe_inner(p.tid, s.inner);
        if let Some(worker) = s.inner.worker {
            tracing::info!(
                "worker preceding_signal context={key} frame={} producer_tid={} worker_tid={} handle={:#x} inner_wait_ms={:.3} since_observed_signal_ms={:.3} dominant={} dominant_ms={:.3}",
                p.frame, p.tid, s.inner.tid, s.inner.handle, s.inner.ms,
                worker.ms, worker.dominant.0, worker.dominant.1
            );
        }
    }
}

pub(crate) fn report(frames: u32) {
    // The caller just drained the present-thread phase counters. Retain
    // a baseline for the very first frame of the next reporting interval.
    let mut w = LOG.with_borrow_mut(|slot| {
        let old = std::mem::take(slot);
        slot.prior = Some((snapshot(), crate::draw::drawn()));
        old
    });
    let [tiny, short, mid, long, huge] = w.counts;
    tracing::info!(
        "wait profile v=16 frame={} presenter_tid={} frames={frames} under_1ms={tiny} from_1ms={short} from_5ms={mid} from_16.67ms={long} from_33.33ms={huge} missing_packets={} overflow_signals={}",
        crate::frame::current(),
        crate::host::thread_id(),
        w.missed,
        w.extra
    );
    w.edges[0].report("graphics");
    w.edges[1].report("compute");
    report_workers();
    w.producers
        .sort_unstable_by(|a, b| b.wait_ms.total_cmp(&a.wait_ms));
    for p in w.producers.iter().filter(|p| p.signals != 0) {
        let s = p.span;
        let name = crate::stall::name_of(p.tid);
        tracing::info!(
            "wait producer tid={} name={:?} signals={} wait_ms={:.2} wake_samples={} signal_to_return_est_ms={:.2} spans={} span_ms={:.2} cpu_coverage_ms={:.2} user_ms={:.2} kernel_ms={:.2} off_cpu_est_ms={:.2} unscoped_ms={:.2}",
            p.tid,
            name,
            p.signals,
            p.wait_ms,
            p.packets,
            p.wake_ms,
            p.covered,
            s.ms,
            s.cpu_ms_covered,
            s.user,
            s.kernel,
            (s.cpu_ms_covered - s.user - s.kernel).max(0.),
            (s.ms - s.phases.measured_ms()).max(0.)
        );
        tracing::info!(
            "producer phases_ms tid={} {}",
            p.tid,
            s.phases.milliseconds()
        );
        describe_inner(p.tid, s.inner);
    }
    describe_peak("window", w.peak);
    let f = w.worst;
    if f.ms != 0. {
        tracing::info!(
            "slowest frame={} interval_ms={:.3} draws={} xess_fg={} shown={} unscoped_ms={:.3} phases_ms {}",
            f.id,
            f.ms,
            f.draws,
            f.xess,
            f.output.map_or(-1, i64::from),
            (f.ms - f.phases.measured_ms()).max(0.),
            f.phases.milliseconds()
        );
        if f.wait.ms != w.peak.ms || f.wait.frame != w.peak.frame {
            describe_peak("slowest_frame", f.wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_signal_must_match_generation_and_success() {
        let token = (12 << 35) | 0x998;
        let tag = (12 << 35) | (3 << 32) | 304;
        assert_eq!(decode(token, tag, 0), (3, 304));
        assert_eq!(decode(token, tag, 258), (0, 0));
        assert_eq!(decode(token + (1 << 35), tag, 0), (0, 0));
        assert_eq!(decode(token, token, 0), (0, 0));
    }

    #[test]
    fn worker_signal_carries_only_matching_interval() {
        let _guard = TEST_LOCK.lock().unwrap();
        LAST_EDGE.set(Some((Instant::now() - Duration::from_millis(10), snapshot())));
        LONGEST.set(Inner::default());
        let watch = inner_begin(123);
        inner_signal(123, SignalSource::Event);
        watch.finish(0);
        let sample = LONGEST.take().worker.unwrap();
        assert!(sample.ms >= 10.);
        assert_eq!(sample.dominant.0, "unscoped");
        let watch = inner_begin(123);
        inner_signal(123, SignalSource::Event);
        watch.finish(258);
        assert!(LONGEST.take().worker.is_none());
    }

    #[test]
    fn queues_track_progress_and_skip_bad_samples() {
        let q = |sent, done| QueuePoint { sent, done };
        let mut edge = Edge::default();
        edge.add(q(8, 5), q(9, 7), 10.);
        edge.add(q(9, 7), q(9, 7), 2.);
        edge.add(q(9, 9), q(10, 9), 3.);
        edge.add(q(11, 9), q(11, u64::MAX), 80.);
        assert_eq!(
            (edge.samples, edge.busy, edge.idle, edge.progressed),
            (3, 2, 1, 1)
        );
        assert_eq!(
            (edge.sent, edge.done, edge.busy_ms, edge.static_ms),
            (2, 2, 12., 2.)
        );
    }

    #[test]
    fn worker_totals_are_bounded_and_unknown_waits_still_count() {
        let mut w = Window::default();
        for tid in 0..=SLOTS as u32 + 1 {
            w.record(Peak {
                tid,
                ms: 5.,
                ..Default::default()
            });
        }
        w.record(Peak {
            tid: 1,
            ms: 44.,
            wake: Some(0.1),
            span: Some(Span {
                ms: 50.,
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(w.extra, 1);
        assert_eq!(w.peak.ms, 44.);
        assert_eq!(w.producers[0].wait_ms, 49.);
        assert_eq!(w.producers[0].span.ms, 50.);
        assert_eq!(w.counts, [0, 0, 10, 0, 1]);
    }

    #[test]
    fn cross_thread_wait_report_correlates_and_resets() {
        let _guard = TEST_LOCK.lock().unwrap();
        reset();
        let token = (21 << 35) | 0x912;
        std::thread::spawn(move || {
            signal(token - (1 << 35));
            let scope = larp_core::framephases::enter(larp_core::framephases::Phase::WaitOne);
            std::thread::sleep(Duration::from_millis(2));
            drop(scope);
            signal(token);
        })
        .join()
        .unwrap();
        receive(token, 0x912, 0, Duration::from_millis(5), 2, 1);
        LOG.with_borrow(|w| {
            assert_eq!(w.producers[0].packets, 1);
            assert!(w.peak.span.unwrap().phases.measured_ms() > 0.);
        });
        report(1);
        LOG.with_borrow(|w| assert_eq!(w.peak.ms, 0.));
    }
}
