//! Native 1:1 mouse camera for the title (build 1.0.2.1; RVAs from the
//! preferred base `0x140000000`), on with mouse and keyboard (`LARP_MNK=1`;
//! `LARP_NATIVE_MOUSE=0` leaves the camera to the pad).
//!
//! Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0,
//! TrustNo1, git.gtahub.st/trustno1/Darner, release v2026.12.04.01): the look
//! hook, the pause/menu checks, the radial wheel check and the vehicle seat.
//! Left out: the world map cursor and drag, the menu hover, and the vehicle
//! camera auto-center bypass (the title's own behaviour stays).
//!
//! Hooks `look_pull` (`0x140e4e3d0`), the one consumer that fills the
//! `LookInputBlock` `(dHeading, dPitch)` radian deltas for both of the
//! title's look cameras. When it returns, the raw mouse motion since the last
//! call, times the sensitivity and the title's own zoom scale (`[block +
//! 0x30]`, `[block + 0x34]`), is added to the deltas `[block + 0x00]`
//! (heading) and `[block + 0x04]` (pitch). Every read of the title's data
//! waits for the hook's prologue to match that build's bytes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

use larp_loader::callhook::{self, Regs};

use crate::modules::gameinput::mnk;

const PREFERRED: usize = 0x1_4000_0000;
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];

const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const EXTRA_PAUSE: usize = 0x0745_3ed0;
const UI_MODAL_MGR: usize = 0x09e2_4df8;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

const ENTITY_TYPE_VEHICLE: u8 = 2;
const ENTITY_TYPE_PED: u8 = 3;
const INVALID_HANDLE_IDX: u32 = 0x0001_ffff;
const MODEL_TYPE_MASK: u8 = 0x07;
const MODEL_TYPE_VEHICLE: u8 = 5;
const VEH_MODEL_TYPE_OFF: u64 = 0x1dc;
const VEH_TYPE_AIRCRAFT_MASK: u32 = 0x62;
const PED_COMP_STRIDE: usize = 0x0abb_eecc;
const PED_COMP_MAP: usize = 0x0abb_eed8;
const PED_COMP_POOLS: usize = 0x0abb_eee8;
const PED_COMP_VEH_ALT: usize = 0x46;
const PED_COMP_VEHICLE: usize = 0x47;
const PED_IN_VEHICLE_BIT: u32 = 0x20;
const PED_POOL: usize = 0x0abb_6918;
const ENTITY_POOL_PED: usize = 0x0abb_e7d8;
const GLOBAL_COMP_REGISTRY: usize = 0x0abb_f3b0;
const GLOBAL_COMP_REG_STRIDE: usize = 0x238;
const VEH_SEAT_COMP_SLOT_OFF: usize = 0x77;

const HUD_QUICK_SELECT: u32 = 0x2c79_0e9c; // joaat("hud_quick_select"): weapon / equipment / radio wheel
const HUD_PAUSE_MENU: u32 = 0x01c4_6ad2; // joaat("pause_menu")
const HUD_SHOP_MENU: u32 = 0x4ce0_2008; // joaat("shop_menu")
const RADIAL_HINT_MAX_AGE_US: u64 = 50_000;
static RADIAL_WHEEL_CACHED_US: AtomicU64 = AtomicU64::new(0);
static RADIAL_WHEEL_CACHED: AtomicBool = AtomicBool::new(false);

/// `camFollowAutoCenter::Update` call site (`0x1407c5ee1 -> 0x140b69900`).
const AUTO_CENTER_CALL_SITE: usize = 0x007c_5ee1;
const AUTO_CENTER_TARGET: usize = 0x00b6_9900;

/// Interactive Map UI / InputHandler / MapCam globals & hooks (build 1.0.2.1, base `0x140000000`).
/// Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0, TrustNo1).
const MAP_MGR: usize = 0x074f_c260;
const MAP_INPUT_HANDLER_VTABLE: usize = 0x061b_ae50;
const MAP_UPDATE_ENTRY: usize = 0x0232_2ea0;
const MAP_UPDATE_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const MAP_BIND_INPUT: usize = 0x0232_3df0;
const MAP_BIND_PROLOGUE: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x40];
const MAP_UNBIND_INPUT: usize = 0x0232_2a20;
const MAP_UNBIND_PROLOGUE: [u8; 5] = [0x56, 0x48, 0x83, 0xec, 0x20];
const MAP_UNBIND_CHECK: [u8; 10] = [0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x83, 0x79, 0x48, 0x00];
const MAP_DTOR_ENTRY: usize = 0x0232_2dc0;
const MAP_DTOR_PROLOGUE: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28];
const MAP_GET_CAM_SITE: usize = 0x0232_2ec3;
const MAP_GET_CAM_TARGET: usize = 0x0232_4020;
const MAP_CENTER_CURSOR_SITE: usize = 0x0232_3392;
const MAP_ADD_TARGET_DELTA: usize = 0x022d_aac0;
const MAP_ADD_TARGET_DELTA_PROLOGUE: [u8; 5] = [0x56, 0x48, 0x83, 0xec, 0x60];
const MAP_ZOOM_STEP_PIVOT: usize = 0x022d_af20;
const MAP_ZOOM_STEP_PIVOT_PROLOGUE: [u8; 12] = [0x48, 0x83, 0xec, 0x28, 0x48, 0x83, 0xb9, 0xc0, 0x01, 0x00, 0x00, 0x00];
const MAP_SCREEN_NORM_TO_WORLD: usize = 0x022d_a8c0;
const MAP_SCREEN_NORM_TO_WORLD_PROLOGUE: [u8; 8] = [0x56, 0x48, 0x83, 0xec, 0x30, 0x48, 0x89, 0xce];
const MAP_SET_INTERIOR_MODE: usize = 0x022d_a980;
const MAP_SET_INTERIOR_MODE_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48];
const MAP_ON_DRAG_POST: usize = 0x022c_9be0;
const MAP_ON_DRAG_POST_PROLOGUE: [u8; 8] = [0x56, 0x48, 0x83, 0xec, 0x40, 0xc4, 0xe2, 0x79];
const MAP_SET_CURSOR_NORM: usize = 0x0232_46d0;
const MAP_SET_CURSOR_NORM_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x50, 0xc5];
const MAP_INIT_CURSOR: usize = 0x0232_4060;
const MAP_INIT_CURSOR_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x48, 0x48, 0x89];
const MAP_SET_CURSOR_ACTIVE: usize = 0x0232_40c0;
const MAP_SET_CURSOR_ACTIVE_PROLOGUE: [u8; 8] = [0x48, 0x81, 0xc1, 0x59, 0x01, 0x00, 0x00, 0x45];
const MAP_MARK_PANNED: usize = 0x0232_4120;
const MAP_MARK_PANNED_PROLOGUE: [u8; 8] = [0x38, 0x91, 0x5b, 0x01, 0x00, 0x00, 0x75, 0x01];
const MAP_MGR_RESET_IDLE: usize = 0x022d_dfc0;
const MAP_MGR_RESET_IDLE_PROLOGUE: [u8; 8] = [0xc7, 0x81, 0xb8, 0x04, 0x00, 0x00, 0x00, 0x00];
const MAP_UPDATE_STALE_US: u64 = 250_000;

/// UI focus & hover hit-test RVAs & prologues (build 1.0.2.1, base `0x140000000`).
/// Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0, TrustNo1).
const UI_SCREENS_LOOP: usize = 0x022b_f310;
const UI_SCREENS_LOOP_PROLOGUE: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20];
const FWUI_GET_BOUNDS: usize = 0x0108_abf0;
const FWUI_GET_BOUNDS_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x40, 0x48];
const FWUI_IS_FOCUSABLE_1: usize = 0x0232_f250;
const FWUI_IS_FOCUSABLE_1_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d];
const FWUI_IS_FOCUSABLE_2: usize = 0x02a2_95f0;
const FWUI_IS_FOCUSABLE_2_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d];
const FWUI_DYN_LIST_WIDGET: usize = 0x008e_84e0;
const FWUI_DYN_LIST_WIDGET_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d];
const FWUI_LIST_ITEM_ID0: usize = 0x02a2_bc50;
const FWUI_LIST_ITEM_ID0_PROLOGUE: [u8; 8] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x89, 0xd6];
const FWUI_CTRL_PROCESS_FOCUS: usize = 0x0232_e580;
const FWUI_CTRL_PROCESS_FOCUS_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];
const FWUI_CTRL_SET_TARGET: usize = 0x0232_f300;
const FWUI_CTRL_SET_TARGET_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const FWUI_MGR_PROCESS_FOCUS: usize = 0x02a2_8670;
const FWUI_MGR_PROCESS_FOCUS_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];
const FWUI_MGR_SET_TARGET: usize = 0x02a2_8820;
const FWUI_MGR_SET_TARGET_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];

/// The image, once the look hook is in (0: not hooked).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The image, once its bytes are known to be build 1.0.2.1 (for the read-only checks).
static READ_BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
static AUTO_CENTER_AFTER: AtomicUsize = AtomicUsize::new(0);
static MAP_CAM_AFTER: AtomicUsize = AtomicUsize::new(0);
static LIVE_MAP_HANDLER: AtomicUsize = AtomicUsize::new(0);
static LIVE_MAP_CAM: AtomicUsize = AtomicUsize::new(0);
static LAST_MAP_UPDATE_US: AtomicU64 = AtomicU64::new(0);
static MAP_DRAG_HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static MAP_ZOOM_HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static MAP_HELPERS_OK: AtomicBool = AtomicBool::new(false);
static MAP_RAYCAST_OK: AtomicBool = AtomicBool::new(false);
static LOGGED_MAP_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_LOGGED_SEAT: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// Calls of `look_pull` under way on this thread: `(real_ret, block)`.
    static LOOK_CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    /// Calls of `camFollowAutoCenter::Update` under way on this thread.
    static AUTO_CENTER_CALLS: RefCell<Vec<(u64, u64, f32, f32)>> = const { RefCell::new(Vec::new()) };
    /// Calls of `MapInputHandler::GetCam` under way on this thread.
    static MAP_CAM_CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Reads the title's `ENGINE_TIME_MS` counter (0 when build not yet validated).
pub fn engine_time_ms() -> u32 {
    let base = READ_BASE.load(Ordering::Acquire);
    if base == 0 {
        0
    } else {
        // SAFETY: `READ_BASE` is non-zero only for build 1.0.2.1.
        unsafe { ((base + ENGINE_TIME_MS) as *const u32).read_unaligned() }
    }
}

/// The player's vehicle seat, from the title's entity state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VehicleSeat {
    #[default]
    None,
    Driver,
    AircraftPilot,
    Passenger,
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

fn ptr_ok_u16(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 1) == 0
}

/// The mapped image's size, from its headers.
fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

fn bytes(base: usize, rva: usize, n: usize) -> Vec<u8> {
    if rva.saturating_add(n) > image_size(base) {
        return Vec::new();
    }
    // SAFETY: inside the mapped image, whose headers gave its size.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n) }.to_vec()
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    if !ptr_ok(block) {
        return;
    }
    LOOK_CALLS.with(|c| c.borrow_mut().push((regs.ret, block)));
    regs.ret = AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, block)) = LOOK_CALLS.with(|c| c.borrow_mut().pop()) else {
        std::process::abort();
    };
    // SAFETY: `after_code`'s return-address slot on the stack.
    unsafe { *slot = ret };

    if !mnk::native_mouse_enabled() {
        return;
    }
    let (dx, dy) = mnk::take_mouse_delta_for_block(block as usize, cached_radial_wheel_active());
    if dx == 0 && dy == 0 {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let base = BASE.load(Ordering::Relaxed);
        let sens = mnk::mouse_sensitivity();
        let invert_y = mnk::mouse_invert_y();
        // SAFETY: `block` is the live `LookInputBlock` whose callee just
        // filled `+0x00..+0x38`; `base + ENGINE_TIME_MS` lies inside mapped `.data`.
        unsafe {
            let zoom_x = (block as *const u8)
                .add(0x30)
                .cast::<f32>()
                .read_unaligned();
            let zoom_y = (block as *const u8)
                .add(0x34)
                .cast::<f32>()
                .read_unaligned();
            let sx = if zoom_x.is_finite() && (0.02..=2.0).contains(&zoom_x) {
                zoom_x
            } else {
                1.0
            };
            let sy = if zoom_y.is_finite() && (0.02..=2.0).contains(&zoom_y) {
                zoom_y
            } else {
                1.0
            };
            // Z up, right handed: the mouse right (+dx) turns clockwise
            // (-heading), the mouse up (-dy) raises the pitch.
            let dh = -(dx as f32) * sens * sx;
            let dp = if invert_y { dy as f32 } else { -(dy as f32) } * sens * sy;
            let heading_ptr = (block as *mut u8).cast::<f32>();
            let pitch_ptr = (block as *mut u8).add(0x04).cast::<f32>();
            let cur_h = heading_ptr.read_unaligned();
            let cur_p = pitch_ptr.read_unaligned();
            heading_ptr.write_unaligned(if cur_h.is_finite() { cur_h + dh } else { dh });
            pitch_ptr.write_unaligned(if cur_p.is_finite() { cur_p + dp } else { dp });
            // The block's "looked lately" fields, as a stick that moved.
            let now_ms = ((base + ENGINE_TIME_MS) as *const u32).read_unaligned();
            (block as *mut u8)
                .add(0x8c)
                .cast::<f32>()
                .write_unaligned(1.0);
            (block as *mut u8)
                .add(0x90)
                .cast::<u32>()
                .write_unaligned(now_ms);
            (block as *mut u8).add(0x94).write(1);
        }
    });
}

/// Whether the HUD component `hash` is shown, from the HUD manager's sorted
/// table (`count` entries at `entries`).
unsafe fn hud_comp_visible(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries + (mid * 16) as u64;
        // SAFETY: the caller checked `entries` points at a table of `count` entries.
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                // SAFETY: each pointer is checked before it is read through.
                unsafe {
                    let comp = ((entry + 8) as *const u64).read_unaligned();
                    if !ptr_ok(comp) {
                        return false;
                    }
                    let vtbl = (comp as *const u64).read_unaligned();
                    if !ptr_ok(vtbl)
                        || ((vtbl + 0x28) as *const u64).read_unaligned()
                            != (base + HUD_STD_STATE_VFN) as u64
                    {
                        return false;
                    }
                    if ((comp + 0x3a) as *const u8).read() != 2
                        || ((comp + 0x38) as *const u16).read_unaligned() != 0
                    {
                        return false;
                    }
                    let vis = ((comp + 0x34) as *const u32).read_unaligned();
                    return (vis & 2) != 0 || (vis & 1) == 0;
                }
            }
        }
    }
    false
}

/// The HUD table, when it is there: `(entries, count)`.
unsafe fn hud_table(base: usize) -> Option<(u64, usize)> {
    // SAFETY: `base + UI_HUD_MGR` lies in the known build's `.data`; the
    // manager is checked before it is read through.
    unsafe {
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if !ptr_ok(mgr) {
            return None;
        }
        let entries = ((mgr + 0x20) as *const u64).read_unaligned();
        let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
        ((1..=4096).contains(&count) && ptr_ok(entries)).then_some((entries, count))
    }
}

/// Whether the title shows its weapon / equipment / radio wheel
/// (`hud_quick_select`), and no pause or shop menu.
pub(crate) fn refresh_radial_wheel_cache() -> bool {
    let active = is_radial_wheel_active();
    RADIAL_WHEEL_CACHED.store(active, Ordering::Relaxed);
    RADIAL_WHEEL_CACHED_US.store(mnk::monotonic_us(), Ordering::Release);
    active
}

fn cached_radial_wheel_active() -> bool {
    let last = RADIAL_WHEEL_CACHED_US.load(Ordering::Acquire);
    if last != 0 && mnk::monotonic_us().saturating_sub(last) <= RADIAL_HINT_MAX_AGE_US {
        RADIAL_WHEEL_CACHED.load(Ordering::Relaxed)
    } else {
        is_radial_wheel_active()
    }
}

fn is_radial_wheel_active() -> bool {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
        {
            return false;
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU)
            {
                return false;
            }
            return hud_comp_visible(base, entries, count, HUD_QUICK_SELECT);
        }
    }
    false
}

/// Whether the title is on a pause menu, the map, a front-end or modal
/// screen, or before the world (no local player yet): the mouse is then
/// let go. Never true for another build.
pub fn is_menu_or_paused() -> bool {
    menu_or_paused_cause().is_some()
}

/// Whether the title is on a pause menu, the map or a front-end screen, with a player in the world (for
/// `larp_gpu::pager`'s loan past a lowered stream budget).
fn paused_for_streaming() -> bool {
    matches!(menu_or_paused_cause(), Some(cause) if cause != "no_local_player")
}

/// The first check that makes [`is_menu_or_paused`] true, or `None`.
pub fn menu_or_paused_cause() -> Option<&'static str> {
    let base = READ_BASE.load(Ordering::Acquire);
    if base == 0 {
        return None;
    }
    // SAFETY: `READ_BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0 {
            return Some("frontend");
        }
        if *((base + USER_PAUSE) as *const u8) != 0 {
            return Some("user_pause");
        }
        if *((base + MENU_PAUSE) as *const u8) != 0 {
            return Some("menu_pause");
        }
        if *((base + SYS_PAUSE) as *const u8) != 0 {
            return Some("sys_pause");
        }
        if ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0 {
            return Some("no_local_player");
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU) {
                return Some("hud_pause_menu");
            }
            if hud_comp_visible(base, entries, count, HUD_SHOP_MENU) {
                return Some("hud_shop_menu");
            }
            if hud_comp_visible(base, entries, count, HUD_QUICK_SELECT) {
                return None;
            }
        }
        if ((base + EXTRA_PAUSE) as *const u32).read_unaligned() != 0 {
            return Some("extra_pause");
        }
        let modal_mgr = ((base + UI_MODAL_MGR) as *const u64).read_unaligned();
        if ptr_ok(modal_mgr) && ((modal_mgr + 0x14) as *const u32).read_unaligned() != 0 {
            return Some("modal");
        }
    }
    None
}

/// An entity's component from a `(stride, map, pools)` table.
unsafe fn ecs_slot_ptr(
    ent_idx: usize,
    stride: usize,
    map: u64,
    pools: u64,
    comp_id: usize,
) -> Option<u64> {
    if ent_idx == INVALID_HANDLE_IDX as usize
        || !(1..=512).contains(&stride)
        || comp_id >= stride
        || !ptr_ok_u16(map)
        || !ptr_ok(pools)
    {
        return None;
    }
    // SAFETY: `map` and `pools` were checked, and `comp_id < stride`.
    unsafe {
        let slot = (map as *const u16)
            .add(ent_idx * stride + comp_id)
            .read_unaligned();
        if slot == 0xffff {
            return None;
        }
        let pool_base = ((pools + (comp_id * 16) as u64) as *const u64).read_unaligned();
        let elem_size = ((pools + (comp_id * 16 + 8) as u64) as *const u64).read_unaligned();
        if !ptr_ok(pool_base) || !(1..=0x4_0000).contains(&elem_size) {
            return None;
        }
        let comp = pool_base.checked_add(u64::from(slot).checked_mul(elem_size)?)?;
        ptr_ok(comp).then_some(comp)
    }
}

unsafe fn ped_ecs_comp(base: usize, ped_handle: u32, comp_id: usize) -> Option<u64> {
    if (ped_handle & 0x003e_0000) != 0x0006_0000 {
        return None;
    }
    let ent_idx = (ped_handle & INVALID_HANDLE_IDX) as usize;
    // SAFETY: the table's three words lie in the known build's `.data`.
    unsafe {
        let stride = ((base + PED_COMP_STRIDE) as *const u32).read_unaligned() as usize;
        let map = ((base + PED_COMP_MAP) as *const u64).read_unaligned();
        let pools = ((base + PED_COMP_POOLS) as *const u64).read_unaligned();
        ecs_slot_ptr(ent_idx, stride, map, pools, comp_id)
    }
}

unsafe fn ped_from_pool_ref(base: usize, ped_ref: u32) -> Option<u64> {
    let idx = ped_ref & INVALID_HANDLE_IDX;
    if idx == INVALID_HANDLE_IDX {
        return None;
    }
    // SAFETY: the ped pool, checked word by word before it is read through.
    unsafe {
        let mut pool = ((base + PED_POOL) as *const u64).read_unaligned();
        if !ptr_ok(pool) {
            pool = ((base + ENTITY_POOL_PED) as *const u64).read_unaligned();
        }
        if !ptr_ok(pool) {
            return None;
        }
        let storage = (pool as *const u64).read_unaligned();
        let elem_size = u64::from(((pool + 0x08) as *const u32).read_unaligned());
        let flags_ptr = ((pool + 0x28) as *const u64).read_unaligned();
        let occ_mask = ((pool + 0x30) as *const u32).read_unaligned();
        if !ptr_ok(storage)
            || !ptr_ok(flags_ptr)
            || occ_mask == 0
            || !(1..=0x4_0000).contains(&elem_size)
        {
            return None;
        }
        let flag = ((flags_ptr + u64::from(idx) * 4) as *const u32).read_unaligned();
        if (flag & occ_mask) != occ_mask || (flag & 0x07fe_0000) != (ped_ref & 0xfffe_0000) {
            return None;
        }
        let ped = storage.checked_add(u64::from(idx).checked_mul(elem_size)?)?;
        (ptr_ok(ped) && ((ped + 0x30) as *const u8).read() == ENTITY_TYPE_PED).then_some(ped)
    }
}

unsafe fn vehicle_ped_is_in(base: usize, local_player: u64, ped_handle: u32) -> Option<u64> {
    if !ptr_ok(local_player) {
        return None;
    }
    // SAFETY: every pointer is checked before it is read through.
    unsafe {
        if ((local_player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        if let Some(comp47) = ped_ecs_comp(base, ped_handle, PED_COMP_VEHICLE) {
            let flags = ((comp47 + 0x10) as *const u32).read_unaligned();
            let veh = ((comp47 + 0x898) as *const u64).read_unaligned();
            if (flags & PED_IN_VEHICLE_BIT) != 0
                && ptr_ok(veh)
                && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE
            {
                return Some(veh);
            }
        }
        if let Some(comp46) = ped_ecs_comp(base, ped_handle, PED_COMP_VEH_ALT)
            && (((comp46 + 0xdb2) as *const u8).read() & 1) != 0
        {
            let veh = ((comp46 + 0xda0) as *const u64).read_unaligned();
            if ptr_ok(veh) && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE {
                return Some(veh);
            }
        }
        None
    }
}

unsafe fn veh_seat_comp(base: usize, veh_handle: u32) -> Option<u64> {
    if (veh_handle & 0x003e_0000) != 0x0004_0000 {
        return None;
    }
    let ent_idx = (veh_handle & INVALID_HANDLE_IDX) as usize;
    if ent_idx == INVALID_HANDLE_IDX as usize {
        return None;
    }
    let type_idx = ((veh_handle >> 17) & 0x1f) as usize;
    // SAFETY: the component registry lies in the known build's `.data`.
    unsafe {
        let reg = base + GLOBAL_COMP_REGISTRY + type_idx * GLOBAL_COMP_REG_STRIDE;
        let stride = ((reg + 0x14) as *const u32).read_unaligned() as usize;
        let comp_slot = *((reg + VEH_SEAT_COMP_SLOT_OFF) as *const u8) as usize;
        if comp_slot == 0xff {
            return None;
        }
        let map = ((reg + 0x20) as *const u64).read_unaligned();
        let pools = ((reg + 0x30) as *const u64).read_unaligned();
        ecs_slot_ptr(ent_idx, stride, map, pools, comp_slot)
    }
}

unsafe fn is_ped_driver_of_vehicle(base: usize, veh: u64, local_player: u64) -> bool {
    // SAFETY: `veh` was checked by the caller; the seat manager is resolved and checked.
    unsafe {
        let veh_handle = ((veh + 0x9c) as *const u32).read_unaligned();
        let Some(seat_comp) = veh_seat_comp(base, veh_handle) else {
            return false;
        };
        let seat_mgr = seat_comp + 0x40;
        let driver_seat = *(seat_mgr as *const u8) as usize;
        if driver_seat > 0x0f {
            return false;
        }
        let ped_ref = ((seat_mgr + 0x44 + (driver_seat * 4) as u64) as *const u32).read_unaligned();
        ped_from_pool_ref(base, ped_ref) == Some(local_player)
    }
}

unsafe fn is_aircraft_vehicle(veh: u64) -> bool {
    let veh = veh & !0x0f;
    if !ptr_ok(veh) {
        return false;
    }
    // SAFETY: the vehicle's model info is checked before it is read.
    unsafe {
        let model_info = ((veh + 0x20) as *const u64).read_unaligned();
        if !ptr_ok(model_info)
            || (((model_info + 0x99) as *const u8).read() & MODEL_TYPE_MASK) != MODEL_TYPE_VEHICLE
        {
            return false;
        }
        let veh_type = ((model_info + VEH_MODEL_TYPE_OFF) as *const u32).read_unaligned();
        veh_type <= 6 && ((VEH_TYPE_AIRCRAFT_MASK >> veh_type) & 1) != 0
    }
}

unsafe fn vehicle_seat_for_player(base: usize, local_player: u64) -> VehicleSeat {
    if !ptr_ok(local_player) {
        return VehicleSeat::None;
    }
    // SAFETY: `local_player` is checked before its handle is read.
    unsafe {
        let ped_handle = ((local_player + 0x9c) as *const u32).read_unaligned();
        let Some(veh) = vehicle_ped_is_in(base, local_player, ped_handle) else {
            return VehicleSeat::None;
        };
        if is_ped_driver_of_vehicle(base, veh, local_player) {
            if is_aircraft_vehicle(veh) {
                VehicleSeat::AircraftPilot
            } else {
                VehicleSeat::Driver
            }
        } else {
            VehicleSeat::Passenger
        }
    }
}

/// The local player's vehicle seat (read-only, for the 8 ms input poll).
pub fn vehicle_seat() -> VehicleSeat {
    let base = READ_BASE.load(Ordering::Acquire);
    let seat = if base == 0 || is_menu_or_paused() {
        VehicleSeat::None
    } else {
        // SAFETY: `READ_BASE` is set only for the known build; `LOCAL_PLAYER` lies in its `.data`.
        unsafe {
            vehicle_seat_for_player(base, ((base + LOCAL_PLAYER) as *const u64).read_unaligned())
        }
    };
    let code = match seat {
        VehicleSeat::None => 0,
        VehicleSeat::Driver => 1,
        VehicleSeat::Passenger => 2,
        VehicleSeat::AircraftPilot => 3,
    };
    if LAST_LOGGED_SEAT.swap(code, Ordering::Relaxed) != code {
        tracing::info!(?seat, "mouse and keyboard: vehicle seat changed");
    }
    seat
}

// ---------------------------------------------------------------------------
// Vehicle camera auto-center hold + Native 1:1 World Map cursor / drag / zoom
// + Native Pause Menu hover-to-select (`UI_SCREENS_LOOP`).
// Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0, TrustNo1).
// ---------------------------------------------------------------------------

unsafe fn reset_spring(spring: *mut u8, val: f32) {
    unsafe {
        spring.cast::<f32>().write_unaligned(val);
        spring.add(0x04).cast::<f32>().write_unaligned(0.0);
        spring.add(0x10).cast::<f32>().write_unaligned(val);
        spring.add(0x18).cast::<f32>().write_unaligned(1.0);
    }
}

unsafe fn apply_auto_center_hold(ac: u64, cur_h: f32, cur_p: f32) {
    if !ptr_ok(ac) {
        return;
    }
    let out = [cur_h, cur_p, 0.0f32, 0.0f32];
    unsafe {
        let out_ptr = ((ac + 0xe8) as *const u64).read_unaligned();
        if ptr_ok(out_ptr) {
            (out_ptr as *mut [f32; 4]).write_unaligned(out);
        }
        let ac_ptr = ac as *mut u8;
        ac_ptr.add(0xf0).cast::<[f32; 4]>().write_unaligned(out);
        reset_spring(ac_ptr.add(0x48), 0.0);
        reset_spring(ac_ptr.add(0x64), 0.0);
        reset_spring(ac_ptr.add(0x80), cur_h);
        reset_spring(ac_ptr.add(0x9c), cur_p);
        ac_ptr.add(0x178).cast::<f32>().write_unaligned(0.0);
    }
}

unsafe extern "C" fn auto_center_before(regs: *mut Regs) {
    let regs = unsafe { &mut *regs };
    if !mnk::native_mouse_enabled()
        || !mnk::mouse_captured()
        || (regs.rdx & 0xff) != 0
        || vehicle_seat() == VehicleSeat::None
    {
        return;
    }
    let ac = regs.rcx;
    if !ptr_ok(ac) {
        return;
    }
    let after = AUTO_CENTER_AFTER.load(Ordering::Relaxed);
    if after == 0 {
        return;
    }
    let (cur_h, cur_p) = unsafe {
        let h_ptr = ((ac + 0xd8) as *const u64).read_unaligned();
        let p_ptr = ((ac + 0xe0) as *const u64).read_unaligned();
        if !ptr_ok(h_ptr) || !ptr_ok(p_ptr) {
            return;
        }
        (
            (h_ptr as *const f32).read_unaligned(),
            (p_ptr as *const f32).read_unaligned(),
        )
    };
    if !cur_h.is_finite() || !cur_p.is_finite() {
        return;
    }
    AUTO_CENTER_CALLS.with(|c| c.borrow_mut().push((regs.ret, ac, cur_h, cur_p)));
    regs.ret = after as u64;
}

unsafe extern "C" fn auto_center_after(_rax: u64, slot: *mut u64) {
    let Some((ret, ac, cur_h, cur_p)) = AUTO_CENTER_CALLS.with(|c| c.borrow_mut().pop()) else {
        std::process::abort();
    };
    unsafe { *slot = ret };
    let _ = std::panic::catch_unwind(|| {
        unsafe { apply_auto_center_hold(ac, cur_h, cur_p) };
    });
}

pub fn map_drag_hook_active() -> bool {
    MAP_DRAG_HOOK_ACTIVE.load(Ordering::Relaxed)
}

pub fn map_zoom_hook_active() -> bool {
    MAP_ZOOM_HOOK_ACTIVE.load(Ordering::Relaxed)
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct AlignedVec4([f32; 4]);

#[repr(C)]
#[derive(Clone, Copy)]
struct FwuiHitTarget {
    widget: u64,
    slot_idx: i32,
    sub_idx: i32,
    item_id0: i32,
    item_id1: i32,
}

impl FwuiHitTarget {
    fn widget(widget: u64) -> Self {
        Self {
            widget,
            slot_idx: -1,
            sub_idx: -1,
            item_id0: -1,
            item_id1: -1,
        }
    }
}

fn map_drag_world_delta(
    dx_px: i32,
    dy_px: i32,
    heading_deg: f32,
    zoom: f32,
    sens: f32,
    invert: bool,
) -> [f32; 2] {
    if dx_px == 0 && dy_px == 0 {
        return [0.0, 0.0];
    }
    let sign = if invert { -1.0 } else { 1.0 };
    let u = -(dx_px as f32) * sign;
    let v = (dy_px as f32) * sign;
    let safe_zoom = if zoom.is_finite() && zoom > 0.05 { zoom } else { 1.0 };
    let scale = sens / safe_zoom;
    let rad = if heading_deg.is_finite() { heading_deg.to_radians() } else { 0.0 };
    let (sin_h, cos_h) = rad.sin_cos();
    [(u * cos_h + v * sin_h) * scale, (v * cos_h - u * sin_h) * scale]
}

fn clamp_drag_ray_pair(prev_norm: [f32; 2], cur_norm: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let in_safe_viewport = |p: [f32; 2]| (0.02..=0.98).contains(&p[0]) && (0.12..=0.98).contains(&p[1]);
    if in_safe_viewport(prev_norm) && in_safe_viewport(cur_norm) {
        return (prev_norm, cur_norm);
    }
    let dnx = (cur_norm[0] - prev_norm[0]).clamp(-0.8, 0.8);
    let dny = (cur_norm[1] - prev_norm[1]).clamp(-0.7, 0.7);
    (
        [0.5 - 0.5 * dnx, 0.5 - 0.5 * dny],
        [0.5 + 0.5 * dnx, 0.5 + 0.5 * dny],
    )
}

unsafe fn raycast_map_drag_world_delta(
    base: usize,
    map_cam: u64,
    prev_norm: [f32; 2],
    cur_norm: [f32; 2],
    sens: f32,
    invert: bool,
) -> Option<[f32; 2]> {
    if !MAP_RAYCAST_OK.load(Ordering::Relaxed)
        || prev_norm == cur_norm
        || !prev_norm[0].is_finite()
        || !prev_norm[1].is_finite()
        || !cur_norm[0].is_finite()
        || !cur_norm[1].is_finite()
    {
        return None;
    }
    unsafe {
        let vp_ctx = ((map_cam + 0x1c0) as *const u64).read_unaligned();
        if !ptr_ok(vp_ctx) {
            return None;
        }
        let z_plane = ((map_cam + 0x308) as *const f32).read_unaligned();
        if !z_plane.is_finite() {
            return None;
        }
        type NormToWorldFn = unsafe extern "C" fn(u64, *const [f32; 4], f32, *mut [f32; 4]) -> u8;
        let to_world: NormToWorldFn = std::mem::transmute(base + MAP_SCREEN_NORM_TO_WORLD);
        let (safe_prev, safe_cur) = clamp_drag_ray_pair(prev_norm, cur_norm);
        let a = AlignedVec4([safe_prev[0], safe_prev[1], 0.0, 0.0]);
        let b = AlignedVec4([safe_cur[0], safe_cur[1], 0.0, 0.0]);
        let mut wa = AlignedVec4([f32::NAN; 4]);
        let mut wb = AlignedVec4([f32::NAN; 4]);
        if to_world(vp_ctx, &a.0, z_plane, &mut wa.0) == 0
            || to_world(vp_ctx, &b.0, z_plane, &mut wb.0) == 0
        {
            return None;
        }
        let sign = if invert { -1.0 } else { 1.0 };
        let user_mul = (sens / 2.5) * sign;
        let dx = (wa.0[0] - wb.0[0]) * user_mul;
        let dy = (wa.0[1] - wb.0[1]) * user_mul;
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) || dx.hypot(dy) > 8_000.0 {
            return None;
        }
        Some([dx, dy])
    }
}

unsafe fn ensure_map_cursor_ready(base: usize, handler: u64) {
    if !MAP_HELPERS_OK.load(Ordering::Relaxed) {
        return;
    }
    unsafe {
        if ((handler + 0x159) as *const u8).read() == 0 {
            type InitCursorFn = unsafe extern "C" fn(u64);
            type SetCursorActiveFn = unsafe extern "C" fn(u64, u8);
            let init_cursor: InitCursorFn = std::mem::transmute(base + MAP_INIT_CURSOR);
            let set_active: SetCursorActiveFn = std::mem::transmute(base + MAP_SET_CURSOR_ACTIVE);
            init_cursor(handler);
            set_active(handler, 1);
        }
    }
}

unsafe fn cancel_map_pan_lerp(map_cam: u64) {
    unsafe {
        if ((map_cam + 0x350) as *const u32).read_unaligned() != 0 {
            ((map_cam + 0x350) as *mut u32).write_unaligned(0);
            ((map_cam + 0x478) as *mut u32).write_unaligned(0);
        }
    }
}

unsafe fn notify_map_pan_or_zoom(base: usize, handler: u64) {
    if !MAP_HELPERS_OK.load(Ordering::Relaxed) {
        return;
    }
    unsafe {
        let map_mgr = ((base + MAP_MGR) as *const u64).read_unaligned();
        if ptr_ok(map_mgr) {
            type ResetIdleFn = unsafe extern "C" fn(u64);
            let reset_idle: ResetIdleFn = std::mem::transmute(base + MAP_MGR_RESET_IDLE);
            reset_idle(map_mgr);
        }
        type MarkPannedFn = unsafe extern "C" fn(u64, u8);
        let mark_panned: MarkPannedFn = std::mem::transmute(base + MAP_MARK_PANNED);
        mark_panned(handler, 1);
    }
}

unsafe fn is_map_handler_bound(base: usize, handler: u64) -> bool {
    if base == 0 || !ptr_ok(handler) {
        return false;
    }
    unsafe {
        if (handler as *const u64).read_unaligned() != (base + MAP_INPUT_HANDLER_VTABLE) as u64 {
            return false;
        }
        if ((handler + 0x3c) as *const u8).read() == 0 {
            return false;
        }
        ptr_ok(((handler + 0x48) as *const u64).read_unaligned())
    }
}

unsafe fn is_map_active_at(
    base: usize,
    handler: u64,
    map_cam_override: u64,
    recent_update: bool,
) -> bool {
    if !recent_update || !unsafe { is_map_handler_bound(base, handler) } {
        return false;
    }
    unsafe {
        let map_cam = if ptr_ok(map_cam_override) && (map_cam_override & 0x0f) == 0 {
            map_cam_override
        } else {
            let Some(cam) = widget_from_holder(((handler + 0x30) as *const u64).read_unaligned()) else {
                return false;
            };
            cam
        };
        is_widget_visible(map_cam) && ptr_ok(((map_cam + 0x1c0) as *const u64).read_unaligned())
    }
}

/// True when the title's interactive World Map (`MapInputHandler` + active `MapCam`) is open.
pub fn is_map_active() -> bool {
    if crate::settings::is_open() {
        return false;
    }
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    let handler = LIVE_MAP_HANDLER.load(Ordering::Acquire) as u64;
    let map_cam = LIVE_MAP_CAM.load(Ordering::Acquire) as u64;
    let last_us = LAST_MAP_UPDATE_US.load(Ordering::Acquire);
    let recent = last_us != 0 && mnk::monotonic_us().saturating_sub(last_us) <= MAP_UPDATE_STALE_US;
    unsafe { is_map_active_at(base, handler, map_cam, recent) }
}

unsafe extern "C" fn map_update_entered(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let base = BASE.load(Ordering::Acquire);
    let handler = regs.rcx;
    if base == 0 || !ptr_ok(handler) {
        return;
    }
    unsafe {
        if (handler as *const u64).read_unaligned() != (base + MAP_INPUT_HANDLER_VTABLE) as u64 {
            return;
        }
        if is_map_handler_bound(base, handler) {
            LIVE_MAP_HANDLER.store(handler as usize, Ordering::Release);
            LAST_MAP_UPDATE_US.store(mnk::monotonic_us(), Ordering::Release);
        } else if LIVE_MAP_HANDLER.load(Ordering::Relaxed) == handler as usize {
            LIVE_MAP_HANDLER.store(0, Ordering::Release);
            LIVE_MAP_CAM.store(0, Ordering::Release);
            LAST_MAP_UPDATE_US.store(0, Ordering::Release);
            mnk::set_map_mouse_cursor_active(false);
        }
    }
}

unsafe extern "C" fn map_bind_entered(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let base = BASE.load(Ordering::Acquire);
    let handler = regs.rcx;
    if base == 0 || !ptr_ok(handler) {
        return;
    }
    unsafe {
        if (handler as *const u64).read_unaligned() != (base + MAP_INPUT_HANDLER_VTABLE) as u64
            || !is_map_handler_bound(base, handler)
        {
            return;
        }
        LIVE_MAP_HANDLER.store(handler as usize, Ordering::Release);
        LAST_MAP_UPDATE_US.store(mnk::monotonic_us(), Ordering::Release);
        if let Some(cam) = widget_from_holder(((handler + 0x30) as *const u64).read_unaligned())
            && (cam & 0x0f) == 0
        {
            LIVE_MAP_CAM.store(cam as usize, Ordering::Release);
        }
    }
}

unsafe extern "C" fn map_unbind_or_dtor_entered(regs: *mut Regs) {
    let handler = unsafe { (*regs).rcx as usize };
    if handler != 0 && LIVE_MAP_HANDLER.load(Ordering::Acquire) == handler {
        LIVE_MAP_HANDLER.store(0, Ordering::Release);
        LIVE_MAP_CAM.store(0, Ordering::Release);
        LAST_MAP_UPDATE_US.store(0, Ordering::Release);
        mnk::set_map_mouse_cursor_active(false);
    }
}

unsafe extern "C" fn map_center_cursor_before(regs: *mut Regs) {
    if crate::settings::is_open()
        || !mnk::native_mouse_enabled()
        || !mnk::map_mouse_cursor_active()
    {
        return;
    }
    let regs = unsafe { &*regs };
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || !ptr_ok(regs.rcx) || !ptr_ok(regs.rdx) {
        return;
    }
    let norm = mnk::ui_cursor_norm();
    unsafe {
        (regs.rdx as *mut [f32; 2]).write_unaligned(norm);
        if MAP_HELPERS_OK.load(Ordering::Relaxed) && ((regs.rcx + 0x159) as *const u8).read() == 0 {
            type SetCursorActiveFn = unsafe extern "C" fn(u64, u8);
            let set_active: SetCursorActiveFn = std::mem::transmute(base + MAP_SET_CURSOR_ACTIVE);
            set_active(regs.rcx, 1);
        }
    }
}

unsafe extern "C" fn map_get_cam_before(regs: *mut Regs) {
    let regs = unsafe { &mut *regs };
    let after = MAP_CAM_AFTER.load(Ordering::Relaxed);
    if after == 0 {
        return;
    }
    MAP_CAM_CALLS.with(|c| c.borrow_mut().push(regs.ret));
    regs.ret = after as u64;
}

unsafe extern "C" fn map_cam_returned(rax: u64, slot: *mut u64) {
    let Some(ret) = MAP_CAM_CALLS.with(|c| c.borrow_mut().pop()) else {
        std::process::abort();
    };
    unsafe { *slot = ret };

    let base = BASE.load(Ordering::Acquire);
    if base == 0 || !ptr_ok(rax) || (rax & 0x0f) != 0 {
        let _ = mnk::take_map_drag_step();
        let _ = mnk::take_map_zoom_wheel_delta();
        return;
    }
    LIVE_MAP_CAM.store(rax as usize, Ordering::Release);
    let handler = LIVE_MAP_HANDLER.load(Ordering::Acquire) as u64;
    if !unsafe { is_map_active_at(base, handler, rax, true) } {
        let _ = mnk::take_map_drag_step();
        let _ = mnk::take_map_zoom_wheel_delta();
        return;
    }
    LAST_MAP_UPDATE_US.store(mnk::monotonic_us(), Ordering::Release);
    if !LOGGED_MAP_ACTIVE.swap(true, Ordering::Relaxed) {
        tracing::info!(
            handler = format_args!("{handler:#x}"),
            map_cam = format_args!("{rax:#x}"),
            "mouse and keyboard: live interactive World Map captured"
        );
    }

    if unsafe { ((rax + 0x450) as *const u32).read_unaligned() } != 0 {
        return;
    }

    let drag_step = mnk::take_map_drag_step();
    let wheel_delta = mnk::take_map_zoom_wheel_delta();
    let mouse_cursor = mnk::map_mouse_cursor_active();

    if !mouse_cursor && drag_step.is_none() && wheel_delta == 0 {
        return;
    }

    let _ = std::panic::catch_unwind(|| {
        unsafe {
            if MAP_HELPERS_OK.load(Ordering::Relaxed) && mouse_cursor {
                ensure_map_cursor_ready(base, handler);
                ((rax + 0x48b) as *mut u8).write(2);
                let norm_xy = mnk::ui_cursor_norm();
                type SetCursorNormFn = unsafe extern "C" fn(u64, *const [f32; 2]);
                type SetCursorActiveFn = unsafe extern "C" fn(u64, u8);
                let set_norm: SetCursorNormFn = std::mem::transmute(base + MAP_SET_CURSOR_NORM);
                let set_active: SetCursorActiveFn = std::mem::transmute(base + MAP_SET_CURSOR_ACTIVE);
                set_norm(handler, &norm_xy);
                set_active(handler, 1);
            }

            if let Some(drag) = drag_step {
                ensure_map_cursor_ready(base, handler);
                cancel_map_pan_lerp(rax);
                let sens = 2.5f32;
                let invert = false;
                let world_delta = raycast_map_drag_world_delta(
                    base,
                    rax,
                    drag.prev_norm,
                    drag.cur_norm,
                    sens,
                    invert,
                )
                .unwrap_or_else(|| {
                    let heading = ((rax + 0x238) as *const f32).read_unaligned();
                    let zoom = ((rax + 0x314) as *const f32).read_unaligned();
                    map_drag_world_delta(drag.dx_px, drag.dy_px, heading, zoom, sens, invert)
                });
                if world_delta[0].is_finite()
                    && world_delta[1].is_finite()
                    && (world_delta[0] != 0.0 || world_delta[1] != 0.0)
                {
                    let delta = AlignedVec4([world_delta[0], world_delta[1], 0.0, 0.0]);
                    type AddTargetDeltaFn = unsafe extern "C" fn(u64, *const [f32; 4]) -> u8;
                    let add_delta: AddTargetDeltaFn = std::mem::transmute(base + MAP_ADD_TARGET_DELTA);
                    let _ = add_delta(rax, &delta.0);
                    if MAP_HELPERS_OK.load(Ordering::Relaxed) {
                        ((rax + 0x48b) as *mut u8).write(2);
                        type OnDragPostFn = unsafe extern "C" fn(u64);
                        let on_drag_post: OnDragPostFn = std::mem::transmute(base + MAP_ON_DRAG_POST);
                        on_drag_post(rax);
                        notify_map_pan_or_zoom(base, handler);
                    }
                }
            }

            if wheel_delta != 0 && MAP_ZOOM_HOOK_ACTIVE.load(Ordering::Relaxed) {
                ensure_map_cursor_ready(base, handler);
                cancel_map_pan_lerp(rax);
                let in_interior = ((rax + 0x3cc) as *const u8).read() != 0;
                if in_interior {
                    if wheel_delta < 0 && MAP_HELPERS_OK.load(Ordering::Relaxed) {
                        let map_mgr = ((base + MAP_MGR) as *const u64).read_unaligned();
                        let locked_interior =
                            ptr_ok(map_mgr) && ((map_mgr + 0x486) as *const u8).read() != 0;
                        if !locked_interior {
                            type SetInteriorFn = unsafe extern "C" fn(u64, u8, u8);
                            type SetCursorActiveFn = unsafe extern "C" fn(u64, u8);
                            let set_interior: SetInteriorFn =
                                std::mem::transmute(base + MAP_SET_INTERIOR_MODE);
                            let set_active: SetCursorActiveFn =
                                std::mem::transmute(base + MAP_SET_CURSOR_ACTIVE);
                            set_interior(rax, 0, 1);
                            set_active(handler, 1);
                            notify_map_pan_or_zoom(base, handler);
                        }
                    }
                } else {
                    let steps = (wheel_delta as f32 / 120.0).clamp(-12.0, 12.0);
                    let factor = 1.24_f32.powf(steps);
                    if factor.is_finite() && factor > 0.0 {
                        let [nx, ny] = mnk::ui_cursor_norm();
                        let pivot = AlignedVec4([nx, ny, 0.0, 0.0]);
                        type ZoomStepPivotFn = unsafe extern "C" fn(u64, f32, *const [f32; 4]) -> u8;
                        let zoom_step: ZoomStepPivotFn =
                            std::mem::transmute(base + MAP_ZOOM_STEP_PIVOT);
                        let _ = zoom_step(rax, factor, &pivot.0);
                        if MAP_HELPERS_OK.load(Ordering::Relaxed) {
                            ((rax + 0x48b) as *mut u8).write(2);
                            type OnDragPostFn = unsafe extern "C" fn(u64);
                            let on_drag_post: OnDragPostFn =
                                std::mem::transmute(base + MAP_ON_DRAG_POST);
                            on_drag_post(rax);
                            notify_map_pan_or_zoom(base, handler);
                        }
                    }
                }
            }
        }
    });
}

unsafe fn widget_from_holder(holder: u64) -> Option<u64> {
    if !ptr_ok(holder) {
        return None;
    }
    let w = unsafe { ((holder + 0x10) as *const u64).read_unaligned() };
    ptr_ok(w).then_some(w)
}

unsafe fn is_widget_visible(w: u64) -> bool {
    if !ptr_ok(w) {
        return false;
    }
    unsafe {
        let vtbl = (w as *const u64).read_unaligned();
        if !ptr_ok(vtbl) {
            return false;
        }
        let flags = ((w + 0x148) as *const u32).read_unaligned();
        (flags & 0x400) == 0
            && ((w + 0x153) as *const u8).read() == 1
            && ((w + 0x155) as *const u8).read() == 1
    }
}

unsafe fn is_focus_input_active(ctrl_or_mgr: u64) -> bool {
    if !ptr_ok(ctrl_or_mgr) {
        return false;
    }
    unsafe {
        let p48 = ((ctrl_or_mgr + 0x48) as *const u64).read_unaligned();
        ptr_ok(p48) && ((p48 + 0x20) as *const u8).read() != 0
    }
}

unsafe fn top_root_widget(mut w: u64) -> u64 {
    for _ in 0..16 {
        if !ptr_ok(w) {
            break;
        }
        let parent = unsafe { ((w + 0x70) as *const u64).read_unaligned() };
        if !ptr_ok(parent) || parent == w {
            break;
        }
        w = parent;
    }
    w
}

unsafe fn widget_bounds(base: usize, w: u64) -> Option<[f32; 4]> {
    if base == 0 || !ptr_ok(w) {
        return None;
    }
    let mut rect = AlignedVec4::default();
    unsafe {
        type GetBoundsFn = unsafe extern "C" fn(u64, *mut [f32; 4]);
        let get_bounds: GetBoundsFn = std::mem::transmute(base + FWUI_GET_BOUNDS);
        get_bounds(w, &mut rect.0);
    }
    if rect.0.iter().all(|v| v.is_finite()) && rect.0[2] > 1e-4 && rect.0[3] > 1e-4 {
        Some(rect.0)
    } else {
        None
    }
}

fn rect_contains(rect: [f32; 4], px: f32, py: f32) -> Option<f32> {
    let [x, y, w, h] = rect;
    if !px.is_finite()
        || !py.is_finite()
        || !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return None;
    }
    const EPS: f32 = 0.001;
    if px >= x - EPS && px <= x + w + EPS && py >= y - EPS && py <= y + h + EPS {
        Some(w * h)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum HoverAction {
    CtrlWidget {
        root_ctrl: u64,
        widget: u64,
    },
    CtrlListItem {
        root_ctrl: u64,
        list_ctrl: u64,
        list_ctrl_widget: u64,
        id0: i32,
    },
    MgrWidget {
        root_mgr: u64,
        widget: u64,
    },
    MgrListItem {
        root_mgr: u64,
        list_mgr: u64,
        list_mgr_widget: u64,
        id0: i32,
    },
}

struct HoverBest {
    area: f32,
    action: HoverAction,
}

impl HoverBest {
    fn consider(&mut self, area: f32, action: HoverAction) {
        if area > 0.0 && area < self.area {
            self.area = area;
            self.action = action;
        }
    }
}

unsafe fn find_hovered_list_item(
    base: usize,
    root_w: u64,
    px: f32,
    py: f32,
    depth: usize,
) -> Option<(i32, f32)> {
    unsafe {
        if depth > 5 || !is_widget_visible(root_w) {
            return None;
        }
        let count = ((root_w + 0x16c) as *const i32).read_unaligned();
        let arr = ((root_w + 0x170) as *const u64).read_unaligned();
        if !(1..=512).contains(&count) || !ptr_ok(arr) {
            return None;
        }
        type DynListFn = unsafe extern "C" fn(u64) -> u64;
        type ItemId0Fn = unsafe extern "C" fn(u64, i32) -> i32;
        let dyn_list: DynListFn = std::mem::transmute(base + FWUI_DYN_LIST_WIDGET);
        let item_id0: ItemId0Fn = std::mem::transmute(base + FWUI_LIST_ITEM_ID0);
        let is_list = dyn_list(root_w) != 0;

        let mut best: Option<(i32, f32)> = None;
        for i in 0..(count as usize) {
            let child = ((arr + (i * 8) as u64) as *const u64).read_unaligned();
            if !is_widget_visible(child) {
                continue;
            }
            if let Some((nested_id, nested_area)) =
                find_hovered_list_item(base, child, px, py, depth + 1)
                && best.is_none_or(|(_, b_area)| nested_area < b_area)
            {
                best = Some((nested_id, nested_area));
            }
            if is_list
                && let Some(bounds) = widget_bounds(base, child)
                && let Some(area) = rect_contains(bounds, px, py)
                && best.is_none_or(|(_, b_area)| area < b_area)
            {
                let id0 = item_id0(root_w, i as i32);
                if id0 != -1 {
                    best = Some((id0, area));
                }
            }
        }
        best
    }
}

unsafe fn walk_focus_ctrl(
    base: usize,
    root_ctrl: u64,
    node: u64,
    px: f32,
    py: f32,
    depth: usize,
    best: &mut Option<HoverBest>,
) {
    unsafe {
        if depth > 6 || !ptr_ok(node) || !is_focus_input_active(node) {
            return;
        }
        let child_count = ((node + 0x68) as *const u16).read_unaligned() as usize;
        let children = ((node + 0x60) as *const u64).read_unaligned();
        type IsFocus1Fn = unsafe extern "C" fn(u64) -> u8;
        let is_focus1: IsFocus1Fn = std::mem::transmute(base + FWUI_IS_FOCUSABLE_1);

        if child_count > 0 && child_count <= 256 && ptr_ok(children) {
            for i in 0..child_count {
                let child_ctrl = ((children + (i * 8) as u64) as *const u64).read_unaligned();
                if !ptr_ok(child_ctrl) || !is_focus_input_active(child_ctrl) {
                    continue;
                }
                let Some(cw) = widget_from_holder(((child_ctrl + 0x30) as *const u64).read_unaligned())
                else {
                    continue;
                };
                if !is_widget_visible(cw) {
                    continue;
                }
                let sub_count = ((child_ctrl + 0x68) as *const u16).read_unaligned();
                if sub_count > 0 {
                    walk_focus_ctrl(base, root_ctrl, child_ctrl, px, py, depth + 1, best);
                }
                if is_focus1(child_ctrl) == 0 {
                    continue;
                }
                if ((child_ctrl + 0x1a8) as *const u32).read_unaligned() != 0 {
                    if let Some((id0, area)) = find_hovered_list_item(base, cw, px, py, 0) {
                        let action = HoverAction::CtrlListItem {
                            root_ctrl,
                            list_ctrl: child_ctrl,
                            list_ctrl_widget: cw,
                            id0,
                        };
                        match best {
                            Some(b) => b.consider(area, action),
                            None => *best = Some(HoverBest { area, action }),
                        }
                    }
                } else if sub_count == 0
                    && let Some(bounds) = widget_bounds(base, cw)
                    && let Some(area) = rect_contains(bounds, px, py)
                {
                    let action = HoverAction::CtrlWidget {
                        root_ctrl,
                        widget: cw,
                    };
                    match best {
                        Some(b) => b.consider(area, action),
                        None => *best = Some(HoverBest { area, action }),
                    }
                }
            }
        } else if ((node + 0x1a8) as *const u32).read_unaligned() != 0
            && is_focus1(node) != 0
            && let Some(nw) = widget_from_holder(((node + 0x30) as *const u64).read_unaligned())
            && let Some((id0, area)) = find_hovered_list_item(base, nw, px, py, 0)
        {
            let action = HoverAction::CtrlListItem {
                root_ctrl,
                list_ctrl: node,
                list_ctrl_widget: nw,
                id0,
            };
            match best {
                Some(b) => b.consider(area, action),
                None => *best = Some(HoverBest { area, action }),
            }
        }
    }
}

unsafe fn walk_focus_mgr(
    base: usize,
    root_mgr: u64,
    node: u64,
    px: f32,
    py: f32,
    depth: usize,
    best: &mut Option<HoverBest>,
) {
    unsafe {
        if depth > 6 || !ptr_ok(node) || !is_focus_input_active(node) {
            return;
        }
        let child_count = ((node + 0x60) as *const u16).read_unaligned() as usize;
        let children = ((node + 0x58) as *const u64).read_unaligned();
        type IsFocus2Fn = unsafe extern "C" fn(u64) -> u8;
        let is_focus2: IsFocus2Fn = std::mem::transmute(base + FWUI_IS_FOCUSABLE_2);

        if child_count > 0 && child_count <= 256 && ptr_ok(children) {
            for i in 0..child_count {
                let child_mgr = ((children + (i * 8) as u64) as *const u64).read_unaligned();
                if !ptr_ok(child_mgr) || !is_focus_input_active(child_mgr) {
                    continue;
                }
                let Some(cw) = widget_from_holder(((child_mgr + 0x30) as *const u64).read_unaligned())
                else {
                    continue;
                };
                if !is_widget_visible(cw) {
                    continue;
                }
                let sub_count = ((child_mgr + 0x60) as *const u16).read_unaligned();
                if sub_count > 0 {
                    walk_focus_mgr(base, root_mgr, child_mgr, px, py, depth + 1, best);
                }
                if is_focus2(child_mgr) == 0 {
                    continue;
                }
                if ((child_mgr + 0x198) as *const u32).read_unaligned() != 0 {
                    if let Some((id0, area)) = find_hovered_list_item(base, cw, px, py, 0) {
                        let action = HoverAction::MgrListItem {
                            root_mgr,
                            list_mgr: child_mgr,
                            list_mgr_widget: cw,
                            id0,
                        };
                        match best {
                            Some(b) => b.consider(area, action),
                            None => *best = Some(HoverBest { area, action }),
                        }
                    }
                } else if sub_count == 0
                    && let Some(bounds) = widget_bounds(base, cw)
                    && let Some(area) = rect_contains(bounds, px, py)
                {
                    let action = HoverAction::MgrWidget {
                        root_mgr,
                        widget: cw,
                    };
                    match best {
                        Some(b) => b.consider(area, action),
                        None => *best = Some(HoverBest { area, action }),
                    }
                }
            }
        } else if ((node + 0x198) as *const u32).read_unaligned() != 0
            && is_focus2(node) != 0
            && let Some(nw) = widget_from_holder(((node + 0x30) as *const u64).read_unaligned())
            && let Some((id0, area)) = find_hovered_list_item(base, nw, px, py, 0)
        {
            let action = HoverAction::MgrListItem {
                root_mgr,
                list_mgr: node,
                list_mgr_widget: nw,
                id0,
            };
            match best {
                Some(b) => b.consider(area, action),
                None => *best = Some(HoverBest { area, action }),
            }
        }
    }
}

unsafe extern "C" fn ui_screens_before(regs: *mut Regs) {
    if crate::settings::is_open()
        || !mnk::native_mouse_enabled()
        || is_map_active()
        || mnk::is_menu_dragging()
        || is_radial_wheel_active()
        || !is_menu_or_paused()
    {
        return;
    }
    let Some([nx, ny]) = mnk::take_menu_hover_cursor_if_moved() else {
        return;
    };
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    // SAFETY: `callhook`'s saved volatile registers.
    let regs = unsafe { &*regs };
    let count = (regs.rcx as u32) as usize;
    let screens = regs.rdx;
    if !(1..=64).contains(&count) || !ptr_ok(screens) {
        return;
    }

    let _ = std::panic::catch_unwind(|| {
        unsafe {
            let mut best: Option<HoverBest> = None;
            for idx in 0..count {
                let wrapper = ((screens + (idx * 8) as u64) as *const u64).read_unaligned();
                if !ptr_ok(wrapper) {
                    continue;
                }
                let kind = ((wrapper + 8) as *const u8).read();
                let obj = (wrapper as *const u64).read_unaligned();
                if !ptr_ok(obj) || !is_focus_input_active(obj) {
                    continue;
                }
                let Some(root_w) = widget_from_holder(((obj + 0x30) as *const u64).read_unaligned())
                else {
                    continue;
                };
                if !is_widget_visible(root_w) {
                    continue;
                }
                let top_w = top_root_widget(root_w);
                let (px, py) = if let Some([rx, ry, rw, rh]) = widget_bounds(base, top_w) {
                    (rx + nx * rw, ry + ny * rh)
                } else {
                    (nx, ny)
                };
                match kind {
                    0 => walk_focus_ctrl(base, obj, obj, px, py, 0, &mut best),
                    1 => walk_focus_mgr(base, obj, obj, px, py, 0, &mut best),
                    _ => {}
                }
            }

            let Some(HoverBest { action, .. }) = best else {
                return;
            };
            match action {
                HoverAction::CtrlWidget { root_ctrl, widget } => {
                    type SetTargetFn = unsafe extern "C" fn(u64, *const FwuiHitTarget, u32);
                    let set_target: SetTargetFn = std::mem::transmute(base + FWUI_CTRL_SET_TARGET);
                    let target = FwuiHitTarget::widget(widget);
                    set_target(root_ctrl, &target, 3);
                }
                HoverAction::CtrlListItem {
                    root_ctrl,
                    list_ctrl,
                    list_ctrl_widget,
                    id0,
                } => {
                    if list_ctrl != root_ctrl {
                        type SetTargetFn = unsafe extern "C" fn(u64, *const FwuiHitTarget, u32);
                        let set_target: SetTargetFn =
                            std::mem::transmute(base + FWUI_CTRL_SET_TARGET);
                        let target = FwuiHitTarget::widget(list_ctrl_widget);
                        set_target(root_ctrl, &target, 3);
                    }
                    if ((list_ctrl + 0x19c) as *const i32).read_unaligned() != id0 {
                        ((list_ctrl + 0x180) as *mut u32).write_unaligned(id0 as u32);
                        ((list_ctrl + 0x184) as *mut u32).write_unaligned(u32::MAX);
                        type ProcessFocusFn = unsafe extern "C" fn(u64, u32, u8);
                        let process_focus: ProcessFocusFn =
                            std::mem::transmute(base + FWUI_CTRL_PROCESS_FOCUS);
                        process_focus(list_ctrl, 3, 1);
                    }
                }
                HoverAction::MgrWidget { root_mgr, widget } => {
                    type SetTargetFn = unsafe extern "C" fn(u64, *const FwuiHitTarget, u32);
                    let set_target: SetTargetFn = std::mem::transmute(base + FWUI_MGR_SET_TARGET);
                    let target = FwuiHitTarget::widget(widget);
                    set_target(root_mgr, &target, 2);
                }
                HoverAction::MgrListItem {
                    root_mgr,
                    list_mgr,
                    list_mgr_widget,
                    id0,
                } => {
                    if list_mgr != root_mgr {
                        type SetTargetFn = unsafe extern "C" fn(u64, *const FwuiHitTarget, u32);
                        let set_target: SetTargetFn =
                            std::mem::transmute(base + FWUI_MGR_SET_TARGET);
                        let target = FwuiHitTarget::widget(list_mgr_widget);
                        set_target(root_mgr, &target, 2);
                    }
                    if ((list_mgr + 0x190) as *const i32).read_unaligned() != id0 {
                        ((list_mgr + 0x178) as *mut u32).write_unaligned(id0 as u32);
                        ((list_mgr + 0x17c) as *mut u32).write_unaligned(u32::MAX);
                        type ProcessFocusFn = unsafe extern "C" fn(u64, u32, u8);
                        let process_focus: ProcessFocusFn =
                            std::mem::transmute(base + FWUI_MGR_PROCESS_FOCUS);
                        process_focus(list_mgr, 2, 1);
                    }
                }
            }
        }
    });
}

/// Puts in the native mouse camera when mouse and keyboard is on and the
/// image is build 1.0.2.1 (its hook's prologue matches).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(base: usize) {
    // (also with mouse and keyboard off at the start: the F10 menu may turn it on; the hook
    // acts only while it is on, `look_returned`)
    let found = bytes(base, LOOK_PULL, LOOK_PULL_PROLOGUE.len());
    if found != LOOK_PULL_PROLOGUE {
        tracing::warn!(
            ?found,
            "mouse and keyboard: the title's look function differs (another build?): no mouse camera, no menu or seat checks"
        );
        return;
    }
    READ_BASE.store(base, Ordering::Release);
    // The pager lends past a lowered stream budget while the title is on a menu or the map (not while it
    // loads, before there is a player).
    larp_gpu::pager::set_paused_probe(paused_for_streaming);
    if !mnk::native_mouse_allowed() {
        tracing::info!("mouse and keyboard: native mouse camera off (LARP_NATIVE_MOUSE=0)");
        return;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "mouse and keyboard: no mouse camera (after_stub failed)");
            return;
        }
    };
    AFTER.store(stub, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    // SAFETY: the caller's promise; `hook_entry` checks the 8-byte prologue again.
    match unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        Ok(()) => tracing::info!(
            at = format_args!("{:#x}", PREFERRED + LOOK_PULL),
            sens = mnk::mouse_sensitivity(),
            invert_y = mnk::mouse_invert_y(),
            "mouse and keyboard: native mouse camera hook installed (let go on menus; F6 toggles; [ and ] sensitivity)"
        ),
        Err(e) => {
            BASE.store(0, Ordering::Release);
            tracing::warn!(error = %e, "mouse and keyboard: mouse camera hook not placed");
            return;
        }
    }

    if let Ok(ac_stub) = callhook::after_stub(auto_center_after) {
        AUTO_CENTER_AFTER.store(ac_stub, Ordering::Relaxed);
        match unsafe {
            callhook::redirect_call(
                base + AUTO_CENTER_CALL_SITE,
                base + AUTO_CENTER_TARGET,
                auto_center_before,
            )
        } {
            Ok(()) => tracing::info!(
                site = format_args!("{:#x}", PREFERRED + AUTO_CENTER_CALL_SITE),
                "mouse and keyboard: vehicle camera auto-center bypass installed"
            ),
            Err(e) => tracing::warn!(error = %e, "mouse and keyboard: vehicle auto-center hook skipped"),
        }
    }

    let map_update_ok = unsafe {
        callhook::hook_entry(base + MAP_UPDATE_ENTRY, &MAP_UPDATE_PROLOGUE, map_update_entered)
    }
    .is_ok();
    if map_update_ok {
        let _ = unsafe {
            callhook::hook_entry(base + MAP_BIND_INPUT, &MAP_BIND_PROLOGUE, map_bind_entered)
        };
        if bytes(base, MAP_UNBIND_INPUT, MAP_UNBIND_CHECK.len()) == MAP_UNBIND_CHECK {
            let _ = unsafe {
                callhook::hook_entry(
                    base + MAP_UNBIND_INPUT,
                    &MAP_UNBIND_PROLOGUE,
                    map_unbind_or_dtor_entered,
                )
            };
        }
        let _ = unsafe {
            callhook::hook_entry(base + MAP_DTOR_ENTRY, &MAP_DTOR_PROLOGUE, map_unbind_or_dtor_entered)
        };
    }

    if map_update_ok
        && bytes(base, MAP_ADD_TARGET_DELTA, MAP_ADD_TARGET_DELTA_PROLOGUE.len())
            == MAP_ADD_TARGET_DELTA_PROLOGUE
        && let Ok(map_stub) = callhook::after_stub(map_cam_returned)
    {
        MAP_CAM_AFTER.store(map_stub, Ordering::Relaxed);
        if unsafe {
            callhook::redirect_call(
                base + MAP_GET_CAM_SITE,
                base + MAP_GET_CAM_TARGET,
                map_get_cam_before,
            )
        }
        .is_ok()
        {
            MAP_DRAG_HOOK_ACTIVE.store(true, Ordering::Release);
            let zoom_ok = bytes(base, MAP_ZOOM_STEP_PIVOT, MAP_ZOOM_STEP_PIVOT_PROLOGUE.len())
                == MAP_ZOOM_STEP_PIVOT_PROLOGUE;
            MAP_ZOOM_HOOK_ACTIVE.store(zoom_ok, Ordering::Release);
            let raycast_ok = bytes(
                base,
                MAP_SCREEN_NORM_TO_WORLD,
                MAP_SCREEN_NORM_TO_WORLD_PROLOGUE.len(),
            ) == MAP_SCREEN_NORM_TO_WORLD_PROLOGUE;
            MAP_RAYCAST_OK.store(raycast_ok, Ordering::Release);
            let helpers_ok = bytes(
                base,
                MAP_SET_INTERIOR_MODE,
                MAP_SET_INTERIOR_MODE_PROLOGUE.len(),
            ) == MAP_SET_INTERIOR_MODE_PROLOGUE
                && bytes(base, MAP_ON_DRAG_POST, MAP_ON_DRAG_POST_PROLOGUE.len())
                    == MAP_ON_DRAG_POST_PROLOGUE
                && bytes(base, MAP_SET_CURSOR_NORM, MAP_SET_CURSOR_NORM_PROLOGUE.len())
                    == MAP_SET_CURSOR_NORM_PROLOGUE
                && bytes(base, MAP_INIT_CURSOR, MAP_INIT_CURSOR_PROLOGUE.len())
                    == MAP_INIT_CURSOR_PROLOGUE
                && bytes(base, MAP_SET_CURSOR_ACTIVE, MAP_SET_CURSOR_ACTIVE_PROLOGUE.len())
                    == MAP_SET_CURSOR_ACTIVE_PROLOGUE
                && bytes(base, MAP_MARK_PANNED, MAP_MARK_PANNED_PROLOGUE.len())
                    == MAP_MARK_PANNED_PROLOGUE
                && bytes(base, MAP_MGR_RESET_IDLE, MAP_MGR_RESET_IDLE_PROLOGUE.len())
                    == MAP_MGR_RESET_IDLE_PROLOGUE;
            MAP_HELPERS_OK.store(helpers_ok, Ordering::Release);
            if helpers_ok {
                let _ = unsafe {
                    callhook::redirect_call(
                        base + MAP_CENTER_CURSOR_SITE,
                        base + MAP_SET_CURSOR_NORM,
                        map_center_cursor_before,
                    )
                };
            }
            tracing::info!(
                zoom_ok,
                raycast_ok,
                helpers_ok,
                "mouse and keyboard: native 1:1 World Map cursor, drag & cursor-pivot zoom hooks installed"
            );
        }
    }

    let fwui_ok = bytes(base, FWUI_GET_BOUNDS, FWUI_GET_BOUNDS_PROLOGUE.len())
        == FWUI_GET_BOUNDS_PROLOGUE
        && bytes(base, FWUI_IS_FOCUSABLE_1, FWUI_IS_FOCUSABLE_1_PROLOGUE.len())
            == FWUI_IS_FOCUSABLE_1_PROLOGUE
        && bytes(base, FWUI_IS_FOCUSABLE_2, FWUI_IS_FOCUSABLE_2_PROLOGUE.len())
            == FWUI_IS_FOCUSABLE_2_PROLOGUE
        && bytes(base, FWUI_DYN_LIST_WIDGET, FWUI_DYN_LIST_WIDGET_PROLOGUE.len())
            == FWUI_DYN_LIST_WIDGET_PROLOGUE
        && bytes(base, FWUI_LIST_ITEM_ID0, FWUI_LIST_ITEM_ID0_PROLOGUE.len())
            == FWUI_LIST_ITEM_ID0_PROLOGUE
        && bytes(base, FWUI_CTRL_PROCESS_FOCUS, FWUI_CTRL_PROCESS_FOCUS_PROLOGUE.len())
            == FWUI_CTRL_PROCESS_FOCUS_PROLOGUE
        && bytes(base, FWUI_CTRL_SET_TARGET, FWUI_CTRL_SET_TARGET_PROLOGUE.len())
            == FWUI_CTRL_SET_TARGET_PROLOGUE
        && bytes(base, FWUI_MGR_PROCESS_FOCUS, FWUI_MGR_PROCESS_FOCUS_PROLOGUE.len())
            == FWUI_MGR_PROCESS_FOCUS_PROLOGUE
        && bytes(base, FWUI_MGR_SET_TARGET, FWUI_MGR_SET_TARGET_PROLOGUE.len())
            == FWUI_MGR_SET_TARGET_PROLOGUE;
    if fwui_ok {
        match unsafe {
            callhook::hook_entry(base + UI_SCREENS_LOOP, &UI_SCREENS_LOOP_PROLOGUE, ui_screens_before)
        } {
            Ok(()) => tracing::info!(
                at = format_args!("{:#x}", PREFERRED + UI_SCREENS_LOOP),
                "mouse and keyboard: native menu hover-to-select hook installed"
            ),
            Err(e) => tracing::warn!(
                error = %e,
                "mouse and keyboard: native menu hover-to-select hook skipped"
            ),
        }
    } else {
        tracing::warn!("mouse and keyboard: native menu hover-to-select skipped (fwui prologues differ)");
    }
}
