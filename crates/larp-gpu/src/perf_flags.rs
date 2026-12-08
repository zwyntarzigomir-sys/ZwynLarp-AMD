//! Compile-time constant-folded GPU CPU-overhead optimization flags.
//! All five fast paths are unconditionally enabled so LLVM eliminates
//! `OnceLock` checks and slow fallback branches in hot draw/copy/list loops.

#[inline(always)]
pub(crate) const fn fast_heap_tables() -> bool {
    true
}

#[inline(always)]
pub(crate) const fn opt_copy_batch() -> bool {
    true
}

#[inline(always)]
pub(crate) const fn opt_view_mirror() -> bool {
    true
}

#[inline(always)]
pub(crate) const fn opt_list_reuse() -> bool {
    true
}

#[inline(always)]
pub(crate) const fn opt_release_held() -> bool {
    true
}
