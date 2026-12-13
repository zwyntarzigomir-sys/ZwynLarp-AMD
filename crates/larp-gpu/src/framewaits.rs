//! Where the title's frame stands in the layer, with the card's time
//! summed (`LARP_CARD_TIMES`; nothing otherwise): what the frame line
//! cannot say when no thread and not the card is at its limit.
//!
//! The title's frame is a chain of its own threads:
//! its update thread
//! waits for its render thread, which waits for its submit thread's
//! present and for the card's fence to reach the frame before's value,
//! while the submit thread runs the calls it is posted and waits for the
//! flip event before each present. The layer answers three of those: how
//! long each call of the title's takes ([`call`]), how long the wait for a
//! frame event sleeps ([`slept`]), and how long after the title's signal
//! of a fence the fence has its value ([`signalled`], [`reached`]), which
//! is what the render thread reads from the fence's memory.
//!
//! The title's own waits are semaphores between its threads, and polls
//! with `Sleep`: a spin with `Sleep(0)` on the fence's memory where its
//! render thread ends a frame, and `Sleep(1)` loops where a pool has run
//! out (its transient pages, its command lists, its job slots).
//! The `Sleep` calls are counted by the place in the
//! title that made them ([`title_sleep`]), with the time of the loop
//! around each: how long the render thread stands at the fence, and
//! whether a pool runs out in a frame at all.
//!
//! When in the frame its threads work is told by what they call: the draws
//! they record and the submissions they make, by the millisecond since the
//! present before ([`happened`]). A stretch of the frame with neither is
//! one in which the title records nothing and submits nothing. What its
//! threads do otherwise is theirs, and is in the sampled profile's shares
//! of a processor by thread.

use std::cell::Cell;

#[path = "waitprofile.rs"]
pub mod profile;

static PRESENTER_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[inline]
pub(crate) fn mark_present_thread() {
    // SAFETY: no arguments or preconditions.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    if PRESENTER_ID.load(Relaxed) != id {
        PRESENTER_ID.store(id, Relaxed);
    }
}

#[inline]
pub fn on_present_thread() -> bool {
    // SAFETY: only queries this thread, without touching last error.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() == PRESENTER_ID.load(Relaxed) }
}
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

// A handle can be reused, or signalled by another source. This is a hint
// about a recent registration, never a reason to skip or change a wait.
static FENCE_EVENTS: [AtomicUsize; 256] = [const { AtomicUsize::new(0) }; 256];

fn event_slot(handle: usize) -> &'static AtomicUsize {
    &FENCE_EVENTS[(handle >> 2) % FENCE_EVENTS.len()]
}

pub(crate) fn note_fence_event(handle: usize) {
    if handle != 0 {
        event_slot(handle).store(handle, Relaxed);
    }
}

// One presenting thread. Pack the generation, source and handle (or
// signalling thread) into one word. No locks or clocks on signal paths.
// A signal attempt is observed before entering Windows: it can race with
// another signaller or fail. Never use it to decide whether to wait.
#[derive(Clone, Copy)]
#[repr(u64)]
pub enum SignalSource {
    Event = 1,
    Semaphore = 2,
    Fence = 3,
    Audio = 4,
}

static ACTIVE_WAIT: AtomicU64 = AtomicU64::new(0);
static NEXT_WAIT: AtomicU64 = AtomicU64::new(1);

pub struct WaitWatch(u64);

pub fn watch_wait(handle: usize) -> WaitWatch {
    if handle == 0 || handle > u32::MAX as usize {
        return WaitWatch(0);
    }
    let generation = NEXT_WAIT.fetch_add(1, Relaxed) << 35;
    let token = generation | handle as u64;
    profile::begin();
    ACTIVE_WAIT.store(token, Relaxed);
    WaitWatch(token)
}

#[inline]
pub fn note_signal(handle: usize, source: SignalSource) {
    profile::inner_signal(handle, source);
    let token = ACTIVE_WAIT.load(Relaxed);
    if token == 0 || token as u32 as usize != handle || (token >> 32) & 7 != 0 {
        return;
    }
    // SAFETY: no arguments or preconditions.
    let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let tagged = (token & (!0u64 << 35)) | ((source as u64) << 32) | u64::from(thread);
    if ACTIVE_WAIT.compare_exchange(token, tagged, Relaxed, Relaxed).is_ok() {
        profile::signal(token);
    }
}

impl WaitWatch {
    fn finish(self, result: u32) -> (usize, u32) {
        if self.0 == 0 {
            return (0, 0);
        }
        let token = ACTIVE_WAIT.swap(0, Relaxed);
        if result != 0 || token >> 35 != self.0 >> 35 {
            return (0, 0);
        }
        let source = ((token >> 32) & 7) as usize;
        if source == 0 || source > 4 { (0, 0) } else { (source, token as u32) }
    }
}

#[test]
fn signal_hints_match_only_the_current_wait() {
    let _guard = profile::TEST_LOCK.lock().unwrap();
    let watch = watch_wait(0x129c);
    note_signal(0x1238, SignalSource::Fence);
    note_signal(0x129c, SignalSource::Semaphore);
    note_signal(0x129c, SignalSource::Event);
    let (source, tid) = watch.finish(0);
    assert_eq!(source, 2);
    assert_ne!(tid, 0);
    let watch = watch_wait(0x129c);
    note_signal(0x129c, SignalSource::Event);
    assert_eq!(watch.finish(258), (0, 0));
    assert_eq!(watch_wait(0x129c).finish(0), (0, 0));
}

#[derive(Default, Clone, Copy)]
struct WaitSample {
    sources: [u64; 5],
    hint_us: u64,
    longest_hint_us: u64,
    hint_tid: u32,
    hint_source: usize,
    handle: usize,
    calls: u64,
    timeouts: u64,
    fence_hints: u64,
    total_us: u64,
    max_us: u64,
    limit_ms: u32,
}

impl WaitSample {
    fn add(&mut self, limit: u32, result: u32, elapsed: Duration, hint: bool) {
        let us = elapsed.as_micros() as u64;
        self.calls += 1;
        self.timeouts += u64::from(result == 258);
        self.fence_hints += u64::from(hint);
        self.total_us += us;
        if us >= self.max_us {
            self.max_us = us;
            self.limit_ms = limit;
        }
    }
}

thread_local! {
    // Last entry collects overflow. No allocation or lock on the wait path.
    static SINGLE: std::cell::RefCell<[WaitSample; 33]> = const {
        std::cell::RefCell::new([WaitSample { sources: [0; 5], hint_us: 0, longest_hint_us: 0, hint_tid: 0, hint_source: 0,
            handle: 0, calls: 0, timeouts: 0, fence_hints: 0,
            total_us: 0, max_us: 0, limit_ms: 0 }; 33])
    };
}

pub fn record_single_wait(handle: usize, limit: u32, result: u32, elapsed: Duration, watch: WaitWatch) {
    let token = watch.0;
    let (source, tid) = watch.finish(result);
    if token != 0 {
        profile::receive(token, handle, result, elapsed, source, tid);
    }
    let hint = handle != 0 && result == 0 &&
        event_slot(handle).compare_exchange(handle, 0, Relaxed, Relaxed).is_ok();
    SINGLE.with_borrow_mut(|rows| {
        let index = rows[..32].iter().position(|r| r.calls == 0 || r.handle == handle).unwrap_or(32);
        let row = &mut rows[index];
        if index < 32 {
            row.handle = handle;
        }
        row.add(limit, result, elapsed, hint);
        row.sources[source] += 1;
        if source != 0 {
            let us = elapsed.as_micros() as u64;
            row.hint_us += us;
            if us >= row.longest_hint_us {
                row.longest_hint_us = us;
                row.hint_tid = tid;
                row.hint_source = source;
            }
        }
    });
}

pub(crate) fn report_single_waits() {
    let mut rows = SINGLE.replace([WaitSample::default(); 33]);
    let total_us: u64 = rows.iter().map(|r| r.total_us).sum();
    if total_us != 0 {
        let hints: u64 = rows.iter().map(|r| r.hint_us).sum();
        tracing::info!("wait signals total_ms={:.2} hinted_ms={:.2} unattributed_ms={:.2}",
            total_us as f64 / 1000., hints as f64 / 1000., (total_us - hints) as f64 / 1000.);
    }
    let overflow = rows[32].calls;
    rows[..32].sort_unstable_by_key(|r| std::cmp::Reverse(r.total_us));
    for r in rows[..3].iter().filter(|r| r.calls != 0) {
        tracing::info!(
            "wait_one handle={:#x} calls={} total_ms={:.2} peak_ms={:.2} peak_limit_ms={} timeouts={} fence_hints={} event={} semaphore={} fence={} audio={} unknown={} longest_hint={} hint_tid={} hint_peak_ms={:.2}",
            r.handle, r.calls, r.total_us as f64 / 1000., r.max_us as f64 / 1000., r.limit_ms, r.timeouts, r.fence_hints,
            r.sources[1], r.sources[2], r.sources[3], r.sources[4], r.sources[0],
            ["unknown", "event", "semaphore", "fence", "audio"][r.hint_source],
            r.hint_tid, r.longest_hint_us as f64 / 1000.
        );
    }
    if overflow > 0 {
        tracing::info!("wait_one overflow calls={overflow} total_ms={:.2}", rows[32].total_us as f64 / 1000.);
    }
}

#[test]
fn wait_hint_consumed_once_and_timeout_keeps_peak() {
    let h = 0x1238;
    note_fence_event(h);
    record_single_wait(h, 20, 258, Duration::from_millis(20), WaitWatch(0));
    record_single_wait(h, u32::MAX, 0, Duration::from_millis(3), WaitWatch(0));
    record_single_wait(h, 4, 0, Duration::from_millis(1), WaitWatch(0));
    let r = SINGLE.replace([WaitSample::default(); 33])[0];
    assert_eq!((r.calls, r.timeouts, r.fence_hints), (3, 1, 1));
    assert_eq!((r.total_us, r.max_us, r.limit_ms), (24000, 20000, 20));
}


/// A call of the title's into the layer that its frame's threads make.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Call {
    /// `ExecuteCommandLists` of a queue.
    Execute,
    /// A queue's `Signal` of a fence.
    Signal,
    /// A queue's `Wait` for a fence.
    Wait,
    /// The present.
    Present,
    /// A wait for a frame event that may not block for a whole interval
    /// (the poll of the origin event that takes the frame's token).
    EventPoll,
    /// A wait for a frame event that blocks (the flip event before each
    /// present).
    EventWait,
}

const CALLS: usize = 6;
const NAMES: [&str; CALLS] = [
    "ExecuteCommandLists",
    "a queue's Signal",
    "a queue's Wait",
    "the present",
    "polls of a frame event",
    "blocking waits for a frame event",
];

/// Something the title's threads do in a frame, placed in the frame by
/// when it happens ([`happened`]).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Then {
    /// A draw or dispatch recorded.
    Draw,
    /// An `ExecuteCommandLists` begun.
    Execute,
}

/// The milliseconds after a present that have a count of their own; what
/// happens later is counted in the last.
const SLICES: usize = 48;

/// Per [`Then`] and per millisecond since the present before: how many
/// since the last report.
static AFTER_PRESENT: [[AtomicU64; SLICES]; 2] = [const { [const { AtomicU64::new(0) }; SLICES] }; 2];

/// When the title's last present began, in [`now`]'s nanoseconds.
static PRESENT_AT: AtomicU64 = AtomicU64::new(0);

/// Nanoseconds since the first look at the clock here.
fn now() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// `what` happens now.
#[inline]
pub(crate) fn happened(what: Then) {
    if !crate::cardzones::times() {
        return;
    }
    happened_profiled(what)
}

#[cold]
#[inline(never)]
fn happened_profiled(what: Then) {
    let ms = now().saturating_sub(PRESENT_AT.load(Relaxed)) / 1_000_000;
    AFTER_PRESENT[what as usize][(ms as usize).min(SLICES - 1)].fetch_add(1, Relaxed);
}

/// Per [`Call`] since the last report: calls, their microseconds, the
/// longest one's.
static IN: [[AtomicU64; 3]; CALLS] = [const { [const { AtomicU64::new(0) }; 3] }; CALLS];

/// Since the last report: waits for a frame event that slept, and their
/// microseconds asleep.
static SLEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

thread_local! {
    /// Whether this thread is inside a call counted here: a call of the
    /// title's that another one makes (the extended form of one) counts
    /// once.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// A call being timed ([`call`]).
pub(crate) struct Timed(Option<(Call, Instant)>);

/// The title made the call `what` on this thread: timed until what this
/// returns is dropped.
#[inline]
pub(crate) fn call(what: Call) -> Timed {
    if !crate::cardzones::times() {
        return Timed(None);
    }
    call_profiled(what)
}

#[cold]
#[inline(never)]
fn call_profiled(what: Call) -> Timed {
    if INSIDE.replace(true) {
        return Timed(None);
    }
    match what {
        Call::Present => PRESENT_AT.store(now(), Relaxed),
        Call::Execute => happened(Then::Execute),
        _ => {}
    }
    Timed(Some((what, Instant::now())))
}

impl Drop for Timed {
    fn drop(&mut self) {
        let Some((what, since)) = self.0 else { return };
        INSIDE.set(false);
        let us = since.elapsed().as_micros() as u64;
        let sum = &IN[what as usize];
        sum[0].fetch_add(1, Relaxed);
        sum[1].fetch_add(us, Relaxed);
        sum[2].fetch_max(us, Relaxed);
    }
}

/// A wait for a frame event slept `us` microseconds.
#[inline]
pub(crate) fn slept(us: u64) {
    if us == 0 || !crate::cardzones::times() {
        return;
    }
    slept_profiled(us)
}

#[cold]
#[inline(never)]
fn slept_profiled(us: u64) {
    SLEPT[0].fetch_add(1, Relaxed);
    SLEPT[1].fetch_add(us, Relaxed);
}

/// The title's signals of fences that have not reached their value, and
/// per fence (its address) since the last report: signals that reached
/// theirs, the microseconds from the signal's call to the value, the
/// longest.
struct Fences {
    pending: Vec<(usize, u64, Instant)>,
    sums: Vec<(usize, [u64; 3])>,
}

static FENCES: Mutex<Fences> = Mutex::new(Fences { pending: Vec::new(), sums: Vec::new() });

/// Signals kept at most: a fence that never takes a value signalled (one
/// released, or moved only by a list's write into its memory) is dropped
/// from the pending ones here.
const PENDING_MOST: usize = 4096;

/// The title called a queue's `Signal` of `fence` to `value`.
#[inline]
pub(crate) fn signalled(fence: usize, value: u64) {
    if !crate::cardzones::times() {
        return;
    }
    signalled_profiled(fence, value)
}

#[cold]
#[inline(never)]
fn signalled_profiled(fence: usize, value: u64) {
    let mut fences = FENCES.lock().unwrap_or_else(|e| e.into_inner());
    if fences.pending.len() >= PENDING_MOST {
        fences.pending.clear();
    }
    fences.pending.push((fence, value, Instant::now()));
}

/// `fence` has taken `value`: the title's signals of it up to there have
/// what they asked for.
#[inline]
pub(crate) fn reached(fence: usize, value: u64) {
    if !crate::cardzones::times() {
        return;
    }
    reached_profiled(fence, value)
}

#[cold]
#[inline(never)]
fn reached_profiled(fence: usize, value: u64) {
    let mut fences = FENCES.lock().unwrap_or_else(|e| e.into_inner());
    let Fences { pending, sums } = &mut *fences;
    pending.retain(|&(f, v, since)| {
        if f != fence || v > value {
            return true;
        }
        let us = since.elapsed().as_micros() as u64;
        let at = sums.iter().position(|s| s.0 == fence).unwrap_or_else(|| {
            sums.push((fence, [0; 3]));
            sums.len() - 1
        });
        let sum = &mut sums[at].1;
        (sum[0], sum[1], sum[2]) = (sum[0] + 1, sum[1] + us, sum[2].max(us));
        false
    });
}

/// The places in the title that call `Sleep`, at most, and one more that
/// sums the calls of any further place (its `at` stays 0).
const PLACES: usize = 256;

/// A place in the title that calls `Sleep` (its offset in the title's
/// image plus one; 0: none yet), and since the last report: its calls,
/// their nanoseconds asleep, the nanoseconds between one call's return
/// and the next from the same place where that was a loop ([`LOOP_GAP`]),
/// and the most milliseconds it asked for.
struct Place {
    at: AtomicUsize,
    sums: [AtomicU64; 4],
}

static SLEEPS: [Place; PLACES + 1] =
    [const { Place { at: AtomicUsize::new(0), sums: [const { AtomicU64::new(0) }; 4] } }; PLACES + 1];

/// The sums of the place `key`, which takes a free one the first time.
fn place(key: usize) -> &'static [AtomicU64; 4] {
    for place in &SLEEPS[..PLACES] {
        let at = match place.at.load(Relaxed) {
            0 => place.at.compare_exchange(0, key, Relaxed, Relaxed).err().unwrap_or(key),
            at => at,
        };
        if at == key {
            return &place.sums;
        }
    }
    &SLEEPS[PLACES].sums
}

/// Two `Sleep` calls from one place on one thread are passes of one loop
/// when the second comes this soon after the first returned: the title's
/// polls test a word and sleep again.
const LOOP_GAP: Duration = Duration::from_micros(100);

thread_local! {
    /// This thread's last `Sleep` counted: the place, and when it returned.
    static LAST_SLEEP: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
}

/// The title called `Sleep(ms)` from `at` (the return address's offset in
/// its image; 0: from below it), and `sleep` makes the call.
#[inline]
pub fn title_sleep(at: usize, ms: u32, sleep: impl FnOnce()) {
    let _phase = larp_core::framephases::enter(larp_core::framephases::Phase::TitleSleep);
    if !crate::cardzones::times() {
        return sleep();
    }
    title_sleep_profiled(at, ms, sleep)
}

#[cold]
#[inline(never)]
fn title_sleep_profiled(at: usize, ms: u32, sleep: impl FnOnce()) {
    let key = at + 1;
    let sums = place(key);
    let began = Instant::now();
    if let Some((last, returned)) = LAST_SLEEP.get()
        && last == key
    {
        let gap = began.duration_since(returned);
        if gap < LOOP_GAP {
            sums[2].fetch_add(gap.as_nanos() as u64, Relaxed);
        }
    }
    sleep();
    let returned = Instant::now();
    sums[0].fetch_add(1, Relaxed);
    sums[1].fetch_add(returned.duration_since(began).as_nanos() as u64, Relaxed);
    sums[3].fetch_max(u64::from(ms), Relaxed);
    LAST_SLEEP.set(Some((key, returned)));
}

/// The report's line for the title's `Sleep` calls.
fn sleeps(frames: f64) {
    let mut places: Vec<(usize, [u64; 4])> = SLEEPS
        .iter()
        .filter_map(|p| {
            let sums = p.sums.each_ref().map(|c| c.swap(0, Relaxed));
            (sums[0] > 0).then(|| (p.at.load(Relaxed), sums))
        })
        .collect();
    if places.is_empty() {
        return;
    }
    places.sort_by_key(|p| std::cmp::Reverse(p.1[1] + p.1[2]));
    let ms = |ns: u64| ns as f64 / 1e6 / frames;
    let all: u64 = places.iter().map(|p| p.1[1] + p.1[2]).sum();
    let named: Vec<String> = places
        .iter()
        .take(12)
        .map(|&(at, [calls, asleep, between, most])| {
            let place = match at {
                0 => "further places".to_owned(),
                1 => "below the title's image".to_owned(),
                at => format!("+{:#x}", at - 1),
            };
            format!(
                "{place} Sleep({most}) {:.1} calls, {:.3} ms asleep, {:.3} ms between the calls of a loop",
                calls as f64 / frames,
                ms(asleep),
                ms(between)
            )
        })
        .collect();
    tracing::info!(
        "the title's own Sleep calls (LARP_CARD_TIMES), per frame over {frames:.0} frames, by the place in the title's image that called (the return address; the heaviest of {} places, {:.2} ms in all of them, threads added up): {}",
        places.len(),
        ms(all),
        named.join("; "),
    );
}

/// Behind the report of the card's time: the sums here since the last
/// report, `frames` being the frames of that time.
pub(crate) fn report(frames: f64) {
    sleeps(frames);
    // A frame's count in each millisecond, as far as the last that has one.
    let by_ms = |what: Then, decimals: usize| {
        let mut counts: Vec<u64> = AFTER_PRESENT[what as usize].iter().map(|c| c.swap(0, Relaxed)).collect();
        counts.truncate(counts.iter().rposition(|&n| n > 0).map_or(0, |last| last + 1));
        counts.iter().map(|&n| format!("{:.decimals$}", n as f64 / frames)).collect::<Vec<_>>().join(" ")
    };
    let (draws, executes) = (by_ms(Then::Draw, 0), by_ms(Then::Execute, 1));
    if !draws.is_empty() {
        tracing::info!(
            "the title's frame by the millisecond after its present (LARP_CARD_TIMES), per frame over {frames:.0} frames, \
             from the first millisecond on (the {SLICES}th has all that came later): draws and dispatches recorded: {draws}; \
             ExecuteCommandLists begun: {executes}",
        );
    }
    let calls: Vec<String> = IN
        .iter()
        .zip(NAMES)
        .filter_map(|(sum, name)| {
            let [n, us, longest] = sum.each_ref().map(|c| c.swap(0, Relaxed));
            (n > 0).then(|| {
                format!("{name} {:.2} ({:.1}, {:.2})", us as f64 / 1e3 / frames, n as f64 / frames, longest as f64 / 1e3)
            })
        })
        .collect();
    let [slept, slept_us] = SLEPT.each_ref().map(|c| c.swap(0, Relaxed));
    let mut sums = std::mem::take(&mut FENCES.lock().unwrap_or_else(|e| e.into_inner()).sums);
    sums.sort_by_key(|s| std::cmp::Reverse(s.1[0]));
    let fences: Vec<String> = sums
        .iter()
        .map(|&(fence, [n, us, longest])| {
            format!(
                "{fence:#x} {:.1} a frame, {:.2} ms on average, {:.2} at most",
                n as f64 / frames,
                us as f64 / 1e3 / n.max(1) as f64,
                longest as f64 / 1e3
            )
        })
        .collect();
    if calls.is_empty() && fences.is_empty() {
        return;
    }
    tracing::info!(
        "the title's frame in the layer (LARP_CARD_TIMES), per frame over {frames:.0} frames: its calls as ms inside (calls a \
         frame, the longest in ms): {}; of the waits for a frame event {:.1} a frame slept, {:.2} ms; from the title's signal \
         of a fence to the fence's value: {}",
        calls.join("; "),
        slept as f64 / frames,
        slept_us as f64 / 1e3 / frames,
        if fences.is_empty() { "none signalled".to_owned() } else { fences.join("; ") },
    );
}
