//! The title's `Sleep`, passed to the host with the call's place in the
//! title noted for the frame's waits (`larp_gpu::framewaits`): its
//! polls sleep where its render thread ends a frame and where one of its
//! pools has run out, and only the place tells those apart.
#![allow(non_snake_case)]

use crate::{HleModule, hle_export, runtime};
use larp_core::framephases::{Phase, enter};
use windows_sys::Win32::Foundation::{GetLastError, SetLastError, HANDLE};
use windows_sys::Win32::System::Threading as win;

// Also measure recent signal producers. Preserve the last-error slot
// across TLS and clock queries, including on untracked threads.
#[inline]
fn producer_or_worker() -> bool {
    // SAFETY: the last-error slot belongs to this thread.
    unsafe {
        let saved = GetLastError();
        let active = larp_gpu::framewaits::profile::tracking() || larp_gpu::framewaits::profile::observing_worker();
        SetLastError(saved);
        active
    }
}
#[inline]
fn measured<R>(phase: Phase, call: impl FnOnce() -> R) -> R {
    if !larp_gpu::framewaits::on_present_thread() && !producer_or_worker() {
        return call();
    }
    measured_on_present(phase, call)
}

#[inline]
fn measured_on_present<R>(phase: Phase, call: impl FnOnce() -> R) -> R {
    // SAFETY: both functions refer only to this thread's last-error slot.
    unsafe {
        let saved = GetLastError();
        let scope = enter(phase);
        SetLastError(saved);
        let result = call();
        let status = GetLastError();
        drop(scope);
        SetLastError(status);
        result
    }
}

#[inline]
fn single(handle: HANDLE, ms: u32, call: impl FnOnce() -> u32) -> u32 {
    if !larp_gpu::framewaits::on_present_thread() {
        if !producer_or_worker() { return call(); }
        if ms == 0 { return measured_on_present(Phase::Poll, call); }
        // Track worker wait time without claiming the producer's single
        // nested watch or propagating instrumentation to a third hop.
        // SAFETY: preserve this thread's last-error state around TLS.
        let producer = unsafe {
            let saved = GetLastError();
            let active = larp_gpu::framewaits::profile::tracking();
            SetLastError(saved);
            active
        };
        if !producer { return measured_on_present(Phase::WaitOne, call); }
        // SAFETY: no shared Windows state is changed by instrumentation.
        unsafe {
            let saved = GetLastError();
            let scope = enter(Phase::WaitOne);
            let inner = larp_gpu::framewaits::profile::inner_begin(handle as usize);
            SetLastError(saved);
            let result = call();
            let status = GetLastError();
            inner.finish(result);
            drop(scope);
            SetLastError(status);
            return result;
        }
    }
    if ms == 0 {
        return measured_on_present(Phase::Poll, call);
    }
    // SAFETY: preserve the last-error slot across clock and TLS access.
    unsafe {
        let saved = GetLastError();
        let scope = enter(Phase::WaitOne);
        let watch = larp_gpu::framewaits::watch_wait(handle as usize);
        let start = std::time::Instant::now();
        SetLastError(saved);
        let result = call();
        let status = GetLastError();
        let elapsed = start.elapsed();
        drop(scope);
        larp_gpu::framewaits::record_single_wait(handle as usize, ms, result, elapsed, watch);
        SetLastError(status);
        result
    }
}

extern "system" fn SetEvent(handle: HANDLE) -> i32 {
    // SAFETY: forward unchanged, including thread-local error state.
    unsafe {
        let saved = GetLastError();
        larp_gpu::framewaits::note_signal(handle as usize, larp_gpu::framewaits::SignalSource::Event);
        SetLastError(saved);
        win::SetEvent(handle)
    }
}

extern "system" fn ReleaseSemaphore(handle: HANDLE, count: i32, previous: *mut i32) -> i32 {
    // SAFETY: Windows validates the handle and the optional output pointer.
    unsafe {
        let saved = GetLastError();
        larp_gpu::framewaits::note_signal(handle as usize, larp_gpu::framewaits::SignalSource::Semaphore);
        SetLastError(saved);
        win::ReleaseSemaphore(handle, count, previous)
    }
}

extern "system" fn WaitForSingleObject(handle: HANDLE, ms: u32) -> u32 {
    // SAFETY: forward the caller's handle and timeout as received.
    single(handle, ms, || unsafe {
        win::WaitForSingleObject(handle, ms)
    })
}

extern "system" fn WaitForSingleObjectEx(handle: HANDLE, ms: u32, alertable: i32) -> u32 {
    // SAFETY: same ABI, including the alertable flag.
    single(handle, ms, || unsafe {
        win::WaitForSingleObjectEx(handle, ms, alertable)
    })
}

extern "system" fn WaitForMultipleObjects(n: u32, handles: *const HANDLE, all: i32, ms: u32) -> u32 {
    // SAFETY: the title supplies the array for the duration of this call.
    measured(if ms == 0 { Phase::Poll } else { Phase::WaitMany }, || unsafe {
        win::WaitForMultipleObjects(n, handles, all, ms)
    })
}

extern "system" fn EnterCriticalSection(section: *mut win::CRITICAL_SECTION) {
    // SAFETY: the title supplies its initialized critical section.
    measured(Phase::Critical, || unsafe { win::EnterCriticalSection(section) });
}

extern "system" fn SleepConditionVariableCS(
    condition: *mut win::CONDITION_VARIABLE, section: *mut win::CRITICAL_SECTION, ms: u32,
) -> i32 {
    // SAFETY: the title supplies its condition variable and held critical section.
    measured(if ms == 0 { Phase::Poll } else { Phase::Critical }, || unsafe {
        win::SleepConditionVariableCS(condition, section, ms)
    })
}


/// `Sleep(ms)`: the return address is the place, and it is on the stack
/// only here, before any frame of ours.
#[unsafe(naked)]
extern "system" fn Sleep(_ms: u32) {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym sleep_from)
}

/// `Sleep(ms)` called from `caller`.
extern "system" fn sleep_from(ms: u32, caller: usize) {
    // An offset past the image's end is a caller above the title, and
    // reads as one.
    let place = runtime::main_image().and_then(|base| caller.checked_sub(base)).unwrap_or(0);
    // SAFETY: plain wait.
    larp_gpu::framewaits::title_sleep(place, ms, || unsafe { windows_sys::Win32::System::Threading::Sleep(ms) });
}

#[test]
fn timed_wait_preserves_status_and_timeout() {
    // SAFETY: the event and last-error state are private to this test.
    unsafe {
        let event = win::CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        assert!(!event.is_null());
        assert_eq!(WaitForSingleObject(event, 0), 258);
        assert_ne!(SetEvent(event), 0);
        let sem = win::CreateSemaphoreW(std::ptr::null(), 0, 1, std::ptr::null());
        assert!(!sem.is_null());
        let mut previous = -1;
        assert_ne!(ReleaseSemaphore(sem, 1, &mut previous), 0);
        assert_eq!(previous, 0);
        assert_eq!(WaitForSingleObject(sem, 1), 0);
        assert_eq!(WaitForSingleObject(sem, 0), 258);
        windows_sys::Win32::Foundation::CloseHandle(sem);
        assert_eq!(WaitForSingleObjectEx(event, 0, 0), 0);
        assert_eq!(WaitForMultipleObjects(1, &event, 1, 10), 0);
        windows_sys::Win32::Foundation::CloseHandle(event);
        SetLastError(42);
        let result = measured_on_present(Phase::WaitOne, || {
            assert_eq!(GetLastError(), 42);
            SetLastError(123);
            17
        });
        let status = GetLastError();
        assert_eq!((result, status), (17, 123));
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "waits",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports: vec![
            hle_export!(Sleep),
            hle_export!(SetEvent),
            hle_export!(ReleaseSemaphore),
            hle_export!(WaitForSingleObject),
            hle_export!(WaitForSingleObjectEx),
            hle_export!(WaitForMultipleObjects),
            hle_export!(EnterCriticalSection),
            hle_export!(SleepConditionVariableCS),
        ],
    }
}
