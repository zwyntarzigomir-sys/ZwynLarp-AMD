//! Mouse and keyboard as one gamepad (`LARP_MNK=1`; off unless set).
//!
//! Ported from Darner (GPL-3.0, TrustNo1, git.gtahub.st/trustno1/Darner,
//! release v2026.12.04.01: `crates/darner-hle/src/modules/gameinput.rs` and
//! `mnk.rs`, `crates/darner-core/src/pad.rs`), so a player gets the same keys
//! and the same mouse as there:
//!
//! - the mouse turns the title's camera 1:1 (`crate::mousehook`): Windows raw
//!   input, no pointer speed or acceleration, `LARP_MOUSE_SENS` radians per
//!   count (default 0.0015) times the title's own zoom scale, `[` and `]` a
//!   step of 15% down and up while playing (logged, not saved),
//!   `LARP_MOUSE_INVERT_Y=1` turns up and down around;
//! - the mouse is captured (hidden, kept in the window) while the world is
//!   played, and let go on pause menus, the map, the F10 menu, the title's
//!   own menus, when the window loses focus, and with F6 (F6 again, or a
//!   click in the window, takes it back);
//! - the mouse buttons by seat: on foot, as a passenger and flying, left =
//!   RT (fire), right = LT (aim); driving, left = RB, right = LB; middle = R3
//!   everywhere;
//! - the keys: Darner's stand-in table (WASD move, I/J/K/L look, Z/C
//!   triggers, Space, R, Shift and Ctrl, the letters by where they are on
//!   the keyboard) plus `bindings.ini` (`LARP_MNK_BINDINGS`, Darner's file
//!   format; unset: `bindings.ini` in the package's folder or `bin\`, else
//!   Darner's own default): a key the file binds drives
//!   only what the file says. `LARP_BINDINGS_ONLY=1`: the file's keys alone.
//!   In the driver's seat W and S are throttle and brake (RT, LT);
//! - the weapon wheel: while it is open the mouse pushes the right stick
//!   toward where it moves (`LARP_WHEEL_SENS`, default 0.008).
//!
//! Left out from Darner: the world map's mouse cursor and drag, mouse hover
//! and clicks in the title's menus, mouse wheel bindings, the vehicle camera
//! auto-center bypass and the F1 settings rows. The keyboard keeps pressing
//! the pad when a host pad is in use as well.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

use larp_core::pad::{PadControl, letter_in_layout};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, UP, VIEW, X, Y,
};
use crate::mousehook::{self, VehicleSeat};

const DEFAULT_MOUSE_SENS: f32 = 0.0015;
const MIN_MOUSE_SENS: f32 = 0.00005;
const MAX_MOUSE_SENS: f32 = 0.05;
const DEFAULT_WHEEL_SENS: f32 = 0.008;
const WHEEL_DEADZONE: f32 = 0.28;
/// The key that lets the mouse go and takes it back (F7 to F10 are the layer's own).
pub(crate) const VK_TOGGLE: u32 = 0x75; // F6
/// F5: toggle direct Right-Stick mouse mode for minigames (boat washing, pool, etc.).
pub(crate) const VK_STICK_MODE: u32 = 0x74; // F5
pub(crate) const VK_SENS_DOWN: u32 = 0xDB; // [
pub(crate) const VK_SENS_UP: u32 = 0xDD; // ]

fn var_is(name: &str, value: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == value)
}

fn var_f32(name: &str) -> Option<f32> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

/// Mouse and keyboard is on: `LARP_MNK=1` at the start, then the F10 menu's switch
/// ([`set_enabled`]).
static ON: LazyLock<std::sync::atomic::AtomicBool> =
    LazyLock::new(|| std::sync::atomic::AtomicBool::new(var_is("LARP_MNK", "1")));
/// The mouse may turn the camera while mouse and keyboard is on (`LARP_NATIVE_MOUSE=0` never).
static NATIVE_MOUSE_ALLOWED: LazyLock<bool> = LazyLock::new(|| !var_is("LARP_NATIVE_MOUSE", "0"));
static MOUSE_INVERT_Y: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(var_is("LARP_MOUSE_INVERT_Y", "1")));
static STICK_SENS_BITS: LazyLock<AtomicU32> = LazyLock::new(|| AtomicU32::new(1.0f32.to_bits()));
static BINDINGS_ONLY: LazyLock<bool> = LazyLock::new(|| var_is("LARP_BINDINGS_ONLY", "1"));
static MOUSE_SENS_BITS: LazyLock<AtomicU32> = LazyLock::new(|| {
    let sens = var_f32("LARP_MOUSE_SENS")
        .unwrap_or(DEFAULT_MOUSE_SENS)
        .clamp(MIN_MOUSE_SENS, MAX_MOUSE_SENS);
    AtomicU32::new(sens.to_bits())
});
static WHEEL_SENS: LazyLock<f32> = LazyLock::new(|| {
    var_f32("LARP_WHEEL_SENS")
        .unwrap_or(DEFAULT_WHEEL_SENS)
        .clamp(0.0005, 0.1)
});

/// Mouse and keyboard is on (`LARP_MNK=1`, or the F10 menu's switch).
pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The F10 menu's switch: mouse and keyboard on or off while the title runs. Off lets the
/// mouse go at once; the camera hook and the raw mouse input stay in place and only act
/// while it is on.
pub fn set_enabled(on: bool) {
    if ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if !on {
        on_focus_lost();
    }
    tracing::info!(on, "mouse and keyboard: switched in the menu");
}

/// The mouse turns the camera (on with mouse and keyboard; `LARP_NATIVE_MOUSE=0` off).
pub fn native_mouse_enabled() -> bool {
    enabled() && *NATIVE_MOUSE_ALLOWED
}

/// Whether the camera hook and the raw mouse input are put in place at the start, so the
/// menu's switch can turn mouse and keyboard on later (`LARP_NATIVE_MOUSE=0`: not).
pub(crate) fn native_mouse_allowed() -> bool {
    *NATIVE_MOUSE_ALLOWED
}

pub fn mouse_sensitivity() -> f32 {
    f32::from_bits(MOUSE_SENS_BITS.load(Ordering::Relaxed))
}

pub fn mouse_invert_y() -> bool {
    MOUSE_INVERT_Y.load(Ordering::Relaxed)
}

/// Live setter for mouse sensitivity multiplier (1.0 = default 0.0015 rad/count) from F10.
pub fn set_mouse_sensitivity_mult(mult: f32) {
    let next = (DEFAULT_MOUSE_SENS * mult).clamp(MIN_MOUSE_SENS, MAX_MOUSE_SENS);
    MOUSE_SENS_BITS.store(next.to_bits(), Ordering::Relaxed);
}

/// Live setter for vertical mouse inversion from F10.
pub fn set_mouse_invert_y(invert: bool) {
    MOUSE_INVERT_Y.store(invert, Ordering::Relaxed);
}

/// Live setter for F5 minigame right-stick mouse mode from F10.
pub fn set_stick_mode(on: bool) {
    STICK_MODE.store(on, Ordering::Relaxed);
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    clear_camera_motion();
}

/// Whether F5 minigame right-stick mouse mode is currently active.
pub fn stick_mode_on() -> bool {
    STICK_MODE.load(Ordering::Relaxed)
}

/// Live setter for minigame stick mouse sensitivity multiplier (default 1.0) from F10.
pub fn set_stick_mouse_sens(mult: f32) {
    STICK_SENS_BITS.store(mult.clamp(0.25, 4.0).to_bits(), Ordering::Relaxed);
}

pub fn stick_mouse_sens() -> f32 {
    f32::from_bits(STICK_SENS_BITS.load(Ordering::Relaxed))
}

/// Sensitivity times `factor` (`[`, `]`), within its bounds; logged.
pub fn adjust_mouse_sensitivity(factor: f32) -> f32 {
    let next = (mouse_sensitivity() * factor).clamp(MIN_MOUSE_SENS, MAX_MOUSE_SENS);
    MOUSE_SENS_BITS.store(next.to_bits(), Ordering::Relaxed);
    tracing::info!(
        sensitivity = format_args!("{next:.5}"),
        "mouse and keyboard: mouse sensitivity (LARP_MOUSE_SENS) now"
    );
    next
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_us() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64
}

pub fn monotonic_us() -> u64 {
    now_us()
}

// ---------------------------------------------------------------------------
// Keys: Darner's stand-in table and `bindings.ini`.
// ---------------------------------------------------------------------------

const VK_ESCAPE: u8 = 0x1B;
const VK_TAB: u8 = 0x09;
const VK_RETURN: u8 = 0x0D;
const VK_BACK: u8 = 0x08;
const VK_UP: u8 = 0x26;
const VK_DOWN: u8 = 0x28;
const VK_LEFT: u8 = 0x25;
const VK_RIGHT: u8 = 0x27;

/// The stand-in pad's keys (Darner's table): key, button. The letters are
/// read by where they are on the keyboard ([`pad_key`]).
const FALLBACK_BUTTONS: [(u8, u32); 20] = [
    (VK_ESCAPE, MENU),
    (VK_TAB, VIEW),
    (VK_RETURN, A),
    (VK_BACK, B),
    (b'X', X),
    (b'Y', Y),
    (VK_UP, UP),
    (VK_DOWN, DOWN),
    (VK_LEFT, LEFT),
    (VK_RIGHT, RIGHT),
    (b'Q', LEFT_SHOULDER),
    (b'E', RIGHT_SHOULDER),
    (b'F', LEFT_STICK),
    (b'H', RIGHT_STICK),
    (0x20, A),           // Space
    (b'R', B),           // reload / back
    (0xA0, LEFT_STICK),  // LShift
    (0xA1, LEFT_STICK),  // RShift
    (0xA2, RIGHT_STICK), // LCtrl
    (0xA3, RIGHT_STICK), // RCtrl
];
const KEY_LT: u8 = b'Z';
const KEY_RT: u8 = b'C';
const KEY_MOVE_UP: u8 = b'W';
const KEY_MOVE_DOWN: u8 = b'S';
const KEY_MOVE_LEFT: u8 = b'A';
const KEY_MOVE_RIGHT: u8 = b'D';
const KEY_LOOK_UP: u8 = b'I';
const KEY_LOOK_DOWN: u8 = b'K';
const KEY_LOOK_LEFT: u8 = b'J';
const KEY_LOOK_RIGHT: u8 = b'L';

/// Where the table's letters are (scan code, set 1) and the letter a US
/// layout prints there: the same keys under the fingers on every layout.
const LETTER_POSITIONS: [(u32, u8); 17] = [
    (0x10, b'Q'),
    (0x11, b'W'),
    (0x12, b'E'),
    (0x13, b'R'),
    (0x15, b'Y'),
    (0x17, b'I'),
    (0x1E, b'A'),
    (0x1F, b'S'),
    (0x20, b'D'),
    (0x21, b'F'),
    (0x23, b'H'),
    (0x24, b'J'),
    (0x25, b'K'),
    (0x26, b'L'),
    (0x2C, b'Z'),
    (0x2D, b'X'),
    (0x2E, b'C'),
];

/// Which of the table's keys `key` is: a letter by its place, other keys by
/// their virtual key; 0 for a letter in none of the table's places.
fn pad_key(key: &KeyState) -> u8 {
    match LETTER_POSITIONS
        .iter()
        .find(|(scan, _)| *scan == key.scan_code)
    {
        Some(&(_, letter)) => letter,
        None if key.virtual_key.is_ascii_uppercase() => 0,
        None => key.virtual_key,
    }
}

/// Whether a held key is the one a binding names: the same key, or the left
/// or right one of a binding to plain Shift, Ctrl or Alt.
fn same_key(bound: u8, held: u8) -> bool {
    bound == held
        || matches!(
            (bound, held),
            (0x10, 0xA0 | 0xA1) | (0x11, 0xA2 | 0xA3) | (0x12, 0xA4 | 0xA5)
        )
}

/// Whether `key` is the key a `bindings.ini` binding `bound` names. A key at one of the
/// table's letter places is read by its place only ([`pad_key`]): on AZERTY the key printed Q
/// sits at the US A place and is A, not also the Q a binding like `RB = Q` names (issue 741:
/// moving left took cover too). Other keys (M, V, G, ...) by the layout's virtual key, and
/// Shift, Ctrl and Alt either side ([`same_key`]).
fn binding_held(bound: u8, key: &KeyState) -> bool {
    if LETTER_POSITIONS.iter().any(|(scan, _)| *scan == key.scan_code) {
        pad_key(key) == bound
    } else {
        same_key(bound, key.virtual_key)
    }
}

const BUTTON_NAMES: &[(&str, u32)] = &[
    ("A", A),
    ("B", B),
    ("X", X),
    ("Y", Y),
    ("LB", LEFT_SHOULDER),
    ("RB", RIGHT_SHOULDER),
    ("LS", LEFT_STICK),
    ("RS", RIGHT_STICK),
    ("Menu", MENU),
    ("View", VIEW),
    ("DpadUp", UP),
    ("DpadDown", DOWN),
    ("DpadLeft", LEFT),
    ("DpadRight", RIGHT),
];
/// The triggers, the left stick's four ways, the right stick's.
const AXES: [&str; 10] = [
    "LT",
    "RT",
    "MoveLeft",
    "MoveRight",
    "MoveDown",
    "MoveUp",
    "LookLeft",
    "LookRight",
    "LookDown",
    "LookUp",
];

/// Darner's own `bindings.ini`, for when `LARP_MNK_BINDINGS` names none.
const DEFAULT_BINDINGS: &str = "\
Sensitivity = 0.135
MoveUp = W
MoveDown = S
MoveLeft = A
MoveRight = D
RT = Mouse1
LT = Mouse2
A = Shift, Enter
B = R, Backspace
X = Space
Y = F
LB = Tab
RB = Q
LS = Ctrl
RS = Mouse3
Menu = Esc
View = V
DpadUp = Up
DpadDown = Down
DpadLeft = Left
DpadRight = Right
";

struct Bindings {
    buttons: Vec<(u8, u32)>,
    axes: [Vec<u8>; 10],
}

fn key(name: &str) -> Option<u8> {
    let name = name.trim().to_ascii_uppercase();
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(name.as_bytes()[0]);
    }
    if let Some(hex) = name.strip_prefix("0X") {
        return u8::from_str_radix(hex, 16)
            .ok()
            .filter(|v| *v > 0 && *v < 255);
    }
    Some(match name.as_str() {
        // The mouse buttons are the seat's (see the module); the wheel is not
        // read. Both are accepted so Darner's file loads as it is.
        "MOUSE1" => 1,
        "MOUSE2" => 2,
        "MOUSE3" => 4,
        "MOUSE4" => 5,
        "MOUSE5" => 6,
        "WHEELUP" => 0x0E,
        "WHEELDOWN" => 0x0F,
        "BACKSPACE" => 8,
        "TAB" => 9,
        "ENTER" => 13,
        "SHIFT" => 16,
        "CTRL" => 17,
        "ALT" => 18,
        "ESC" => 27,
        "SPACE" => 32,
        "LEFT" => 37,
        "UP" => 38,
        "RIGHT" => 39,
        "DOWN" => 40,
        _ => return None,
    })
}

fn parse(file: &str) -> Result<Bindings, String> {
    let mut b = Bindings {
        buttons: Vec::new(),
        axes: Default::default(),
    };
    // A byte-order mark (Notepad, PowerShell 5's `Set-Content -Encoding utf8`) is no binding.
    let file = file.strip_prefix('\u{feff}').unwrap_or(file);
    for (i, line) in file.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = || format!("line {}: {}", i + 1, line);
        let (out, input) = line.split_once('=').ok_or_else(err)?;
        let out = out.trim();
        // The old stick mode's setting; the native mouse has its own.
        if out.eq_ignore_ascii_case("Sensitivity") {
            continue;
        }
        let keys = input
            .split(',')
            .map(|k| key(k).ok_or_else(err))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some((_, bit)) = BUTTON_NAMES
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(out))
        {
            b.buttons.extend(keys.into_iter().map(|k| (k, *bit)));
        } else {
            let index = AXES
                .iter()
                .position(|s| s.eq_ignore_ascii_case(out))
                .ok_or_else(err)?;
            b.axes[index].extend(keys);
        }
    }
    Ok(b)
}

static BINDINGS: LazyLock<Bindings> = LazyLock::new(|| {
    let (from, text) = match std::env::var_os("LARP_MNK_BINDINGS") {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => (path.to_string_lossy().into_owned(), text),
            Err(e) => {
                tracing::warn!(path = %path.to_string_lossy(), error = %e, "mouse and keyboard: bindings file not read, Darner's defaults used");
                ("the defaults".to_owned(), DEFAULT_BINDINGS.to_owned())
            }
        },
        // Unset: `bindings.ini` in the package's folder (beside `series-x.cmd`), then in
        // `bin\`, if there is one; else Darner's defaults.
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| {
                let bin = exe.parent()?.to_path_buf();
                let root = bin.parent().map(std::path::Path::to_path_buf);
                root.into_iter().chain(Some(bin)).map(|dir| dir.join("bindings.ini")).find(|f| f.is_file())
            })
            .and_then(|file| std::fs::read_to_string(&file).ok().map(|text| (file.display().to_string(), text)))
            .unwrap_or_else(|| ("the defaults".to_owned(), DEFAULT_BINDINGS.to_owned())),
    };
    match parse(&text) {
        Ok(b) => {
            tracing::info!(
                from,
                buttons = b.buttons.len(),
                bindings_only = *BINDINGS_ONLY,
                "mouse and keyboard: key bindings"
            );
            b
        }
        Err(e) => {
            tracing::warn!(
                from,
                error = e,
                "mouse and keyboard: a binding is wrong, Darner's defaults used"
            );
            parse(DEFAULT_BINDINGS).unwrap_or(Bindings {
                buttons: Vec::new(),
                axes: Default::default(),
            })
        }
    }
});

/// The keys bound to each gamepad control, first choice first, for the keyboard
/// prompts (`larp_game::prompts::use_bound_keys`); `None` while mouse and keyboard
/// is off. The right stick is the mouse, so a look way without a key has none.
/// Ported from Darner (`mnk::prompt_keys`).
pub fn prompt_keys() -> Option<Vec<(PadControl, Vec<u8>)>> {
    enabled().then(|| bound_controls(&BINDINGS))
}

/// [`prompt_keys`] for one set of bindings.
fn bound_controls(b: &Bindings) -> Vec<(PadControl, Vec<u8>)> {
    const BUTTON_CONTROLS: [(u32, PadControl); 14] = [
        (A, PadControl::A),
        (B, PadControl::B),
        (X, PadControl::X),
        (Y, PadControl::Y),
        (LEFT_SHOULDER, PadControl::LeftShoulder),
        (RIGHT_SHOULDER, PadControl::RightShoulder),
        (LEFT_STICK, PadControl::LeftStick),
        (RIGHT_STICK, PadControl::RightStick),
        (MENU, PadControl::Menu),
        (VIEW, PadControl::View),
        (UP, PadControl::Up),
        (DOWN, PadControl::Down),
        (LEFT, PadControl::Left),
        (RIGHT, PadControl::Right),
    ];
    // In `AXES`' order.
    const AXIS_CONTROLS: [PadControl; 10] = [
        PadControl::LeftTrigger,
        PadControl::RightTrigger,
        PadControl::LeftStickLeft,
        PadControl::LeftStickRight,
        PadControl::LeftStickDown,
        PadControl::LeftStickUp,
        PadControl::RightStickLeft,
        PadControl::RightStickRight,
        PadControl::RightStickDown,
        PadControl::RightStickUp,
    ];
    let buttons = BUTTON_CONTROLS.iter().map(|&(bit, control)| {
        let keys = b
            .buttons
            .iter()
            .filter(|&&(_, on)| on == bit)
            .map(|&(key, _)| key);
        (control, keys.collect())
    });
    let axes = AXIS_CONTROLS
        .iter()
        .zip(&b.axes)
        .enumerate()
        .filter(|(i, (_, keys))| *i < 6 || !keys.is_empty())
        .map(|(_, (&control, keys))| (control, keys.clone()));
    buttons.chain(axes).collect()
}

/// For the keyboard prompts: the letter the player's layout prints where the US
/// layout has each of A to Z (Z for W on AZERTY). From Darner.
pub fn printed_letters() -> [u8; 26] {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MAPVK_VSC_TO_VK, MapVirtualKeyExW,
    };
    // SAFETY: plain queries of the calling thread's layout; no pointers.
    let layout = unsafe { GetKeyboardLayout(0) };
    std::array::from_fn(|i| {
        letter_in_layout(b'A' + i as u8, |scan| unsafe {
            MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK, layout)
        })
    })
}

/// The pad from `bindings.ini` alone (`LARP_BINDINGS_ONLY=1`). Driving, MoveUp
/// and MoveDown also press the right and left triggers.
fn bound_only_pad(keys: &[KeyState], b: &Bindings, driving: bool) -> PadState {
    let held = |vk: u8| {
        keys.iter()
            .any(|k| binding_held(vk, k))
    };
    let axis = |i: usize| -> f32 {
        if b.axes[i].iter().any(|&vk| held(vk)) {
            1.0
        } else {
            0.0
        }
    };
    let buttons = b
        .buttons
        .iter()
        .fold(0, |all, &(vk, bit)| if held(vk) { all | bit } else { all });
    let (lt, rt, left_x, up, down) = (axis(0), axis(1), axis(3) - axis(2), axis(5), axis(4));
    let (left_trigger, right_trigger, left_y) = if driving {
        (lt.max(down), rt.max(up), 0.0)
    } else {
        (lt, rt, up - down)
    };
    PadState {
        buttons,
        left_trigger,
        right_trigger,
        left_x,
        left_y,
        right_x: axis(7) - axis(6),
        right_y: axis(9) - axis(8),
    }
}

/// A keyboard key in an axis binding. The native mouse path consumes mouse
/// buttons and wheel events separately, with the current menu and seat rules.
fn axis_keys(keys: &[u8]) -> impl Iterator<Item = u8> + '_ {
    keys.iter().copied().filter(|vk| !matches!(vk, 1 | 2 | 4 | 5 | 6 | 0x0E | 0x0F))
}

/// The merged stand-in pad. Explicit keyboard axis bindings replace their
/// defaults, and a key bound anywhere no longer drives another fallback.
fn merged_pad(keys: &[KeyState], b: &Bindings, driving: bool) -> PadState {
    let held = |vk| keys.iter().any(|key| binding_held(vk, key));
    let fallback_held = |vk| keys.iter().any(|key| pad_key(key) == vk);
    let rebound = |vk| {
        b.buttons.iter().any(|&(bound, _)| same_key(bound, vk))
            || b.axes.iter().any(|axis| axis_keys(axis).any(|bound| same_key(bound, vk)))
    };
    let axis = |i: usize, fallback: u8| -> f32 {
        let mut bound = axis_keys(&b.axes[i]).peekable();
        let active = if bound.peek().is_some() {
            bound.any(held)
        } else {
            fallback_held(fallback) && !rebound(fallback)
        };
        u8::from(active) as f32
    };
    let buttons = FALLBACK_BUTTONS
        .iter()
        .filter(|&&(vk, _)| {
            fallback_held(vk) && !(driving && matches!(vk, 0xA0..=0xA3)) && !rebound(vk)
        })
        .fold(0, |all, (_, bit)| all | bit);
    let buttons = b.buttons.iter().fold(buttons, |all, &(vk, bit)| {
        if held(vk) { all | bit } else { all }
    });
    let (lt, rt) = (axis(0, KEY_LT), axis(1, KEY_RT));
    let (down, up) = (axis(4, KEY_MOVE_DOWN), axis(5, KEY_MOVE_UP));
    let (left_trigger, right_trigger, left_y) = if driving {
        (lt.max(down), rt.max(up), u8::from(fallback_held(0xA0)) as f32 - u8::from(fallback_held(0xA2)) as f32)
    } else {
        (lt, rt, up - down)
    };
    PadState {
        buttons,
        left_trigger,
        right_trigger,
        left_x: axis(3, KEY_MOVE_RIGHT) - axis(2, KEY_MOVE_LEFT),
        left_y,
        right_x: axis(7, KEY_LOOK_RIGHT) - axis(6, KEY_LOOK_LEFT),
        right_y: axis(9, KEY_LOOK_UP) - axis(8, KEY_LOOK_DOWN),
    }
}

fn stand_in_pad(keys: &[KeyState], seat: VehicleSeat) -> PadState {
    let driving = seat == VehicleSeat::Driver;
    if *BINDINGS_ONLY {
        bound_only_pad(keys, &BINDINGS, driving)
    } else {
        merged_pad(keys, &BINDINGS, driving)
    }
}

// ---------------------------------------------------------------------------
// The mouse.
// ---------------------------------------------------------------------------

static GAME_HWND: AtomicUsize = AtomicUsize::new(0);
static RAW_DX: AtomicI32 = AtomicI32::new(0);
static RAW_DY: AtomicI32 = AtomicI32::new(0);
// Separate direct camera motion from virtual stick motion, as in LarpCity AMD v1.3.1.
static CAMERA_DX: AtomicI32 = AtomicI32::new(0);
static CAMERA_DY: AtomicI32 = AtomicI32::new(0);
const CAMERA_LIVE_US: u64 = 100_000;
const CAMERA_BLEND_US: u64 = 1_500;
static CAPTURED: AtomicBool = AtomicBool::new(false);
/// The player has not let the mouse go with F6.
static USER_WANTS: AtomicBool = AtomicBool::new(true);
/// F5: direct mouse -> right-stick mode for minigames (bypasses `look_pull`).
static STICK_MODE: AtomicBool = AtomicBool::new(false);
/// The mouse buttons the window's messages have seen down (bit = virtual key 1, 2, 4).
static LATCHED: AtomicU32 = AtomicU32::new(0);
/// Buttons held when the mouse was taken: not given to the title until let go.
static SWALLOWED: AtomicU32 = AtomicU32::new(0);
/// The block and time of the last delta handed out, and the delta: both of
/// the title's look cameras may ask within one frame.
static BLEND_LATCH: Mutex<(usize, u64, i32, i32)> = Mutex::new((0, 0, 0, 0));
/// The weapon wheel's stick, from the mouse, and whether the wheel was open.
static WHEEL: Mutex<(f32, f32, bool)> = Mutex::new((0.0, 0.0, false));
/// Last timestamp (`now_us`) when the 3D look camera (`look_pull`) consumed mouse motion.
/// If >100 ms have elapsed while captured, the game is in a minigame (pool, pressure washer,
/// turret, lockpick, etc.) and raw mouse motion is automatically routed to the right stick.
static LAST_LOOK_PULL_US: AtomicU64 = AtomicU64::new(0);
/// Accumulated mouse wheel delta (120 per notch).
static WHEEL_DELTA: AtomicI32 = AtomicI32::new(0);
/// Active wheel pulse direction (+1 up, -1 down) and expiry timestamp.
static WHEEL_PULSE_DIR: AtomicI32 = AtomicI32::new(0);
static WHEEL_PULSE_UNTIL_US: AtomicU64 = AtomicU64::new(0);
/// Distance moved while LMB is held in a menu/map (distinguishes drag-to-pan vs click-to-confirm).
static MENU_DRAG_DIST: AtomicI32 = AtomicI32::new(0);
/// Smooth stick velocity `(x, y, last_us)` for minigame right-stick fallback and map panning.
static STICK_VEL: Mutex<(f32, f32, u64)> = Mutex::new((0.0, 0.0, 0));
/// Virtual stick drag `(x, y, active)` while holding Alt / Mouse5 (RS drag) or Mouse4 (LS drag).
static DRAG_STICK: Mutex<(f32, f32, bool)> = Mutex::new((0.0, 0.0, false));
/// Normalized `[0..1, 0..1]` client cursor coordinates for native Pause Menu hover & World Map cursor.
static UI_CURSOR_NX_BITS: AtomicU32 = AtomicU32::new(0.5f32.to_bits());
static UI_CURSOR_NY_BITS: AtomicU32 = AtomicU32::new(0.5f32.to_bits());
static LAST_UI_CLIENT_XY: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static MENU_HOVER_SEQ: AtomicU64 = AtomicU64::new(0);
static MENU_HOVER_CONSUMED_SEQ: AtomicU64 = AtomicU64::new(0);
static MAP_MOUSE_CURSOR_ACTIVE: AtomicBool = AtomicBool::new(false);
static MAP_ZOOM_WHEEL_DELTA: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, Debug)]
pub struct MapDragStep {
    pub prev_norm: [f32; 2],
    pub cur_norm: [f32; 2],
    pub dx_px: i32,
    pub dy_px: i32,
}

#[derive(Default)]
struct MapDragTracker {
    lmb_down: bool,
    lmb_dragged: bool,
    lmb_origin: (i32, i32),
    lmb_last: (i32, i32),
    lmb_origin_norm: [f32; 2],
    lmb_last_norm: [f32; 2],
    mmb_down: bool,
    mmb_dragged: bool,
    mmb_origin: (i32, i32),
    mmb_last: (i32, i32),
    mmb_origin_norm: [f32; 2],
    mmb_last_norm: [f32; 2],
}

static MAP_DRAG_TRACKER: Mutex<MapDragTracker> = Mutex::new(MapDragTracker {
    lmb_down: false,
    lmb_dragged: false,
    lmb_origin: (0, 0),
    lmb_last: (0, 0),
    lmb_origin_norm: [0.5, 0.5],
    lmb_last_norm: [0.5, 0.5],
    mmb_down: false,
    mmb_dragged: false,
    mmb_origin: (0, 0),
    mmb_last: (0, 0),
    mmb_origin_norm: [0.5, 0.5],
    mmb_last_norm: [0.5, 0.5],
});
static MAP_DRAG_STEP: Mutex<Option<MapDragStep>> = Mutex::new(None);

/// Engine-frame-aware UI pulse `(button, start_us, start_engine_ms, delay_one_tick)` so clicks & wheel
/// scrolls are never dropped even at 15-25 FPS, and flick-clicks let `UI_SCREENS_LOOP` focus first.
#[derive(Clone, Copy)]
struct UiPulse {
    button: u32,
    start_us: u64,
    start_engine_ms: u32,
    wait_first_tick: bool,
}

static UI_PULSES: Mutex<Vec<UiPulse>> = Mutex::new(Vec::new());
/// Queued menu wheel steps `(remaining_steps, active_dir, phase_is_gap, phase_start_us, phase_engine_ms)`.
static UI_WHEEL_QUEUE: Mutex<(i32, i32, bool, u64, u32)> = Mutex::new((0, 0, false, 0, 0));

fn push_ui_pulse(button: u32, wait_first_tick: bool) {
    let now = now_us();
    let eng = mousehook::engine_time_ms();
    let mut pulses = lock(&UI_PULSES);
    pulses.retain(|p| p.button != button);
    pulses.push(UiPulse {
        button,
        start_us: now,
        start_engine_ms: eng,
        wait_first_tick,
    });
}

fn ui_phase_elapsed(start_us: u64, start_eng: u32, min_us: u64, min_eng_ticks: u32) -> bool {
    let now = now_us();
    if now.saturating_sub(start_us) > 350_000 {
        return true;
    }
    if now.saturating_sub(start_us) < min_us {
        return false;
    }
    let cur_eng = mousehook::engine_time_ms();
    if start_eng == 0 || cur_eng == 0 {
        return true;
    }
    cur_eng.wrapping_sub(start_eng) >= min_eng_ticks
}

pub fn ui_cursor_norm() -> [f32; 2] {
    [
        f32::from_bits(UI_CURSOR_NX_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0),
        f32::from_bits(UI_CURSOR_NY_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0),
    ]
}

pub fn map_mouse_cursor_active() -> bool {
    MAP_MOUSE_CURSOR_ACTIVE.load(Ordering::Relaxed)
}

pub fn set_map_mouse_cursor_active(active: bool) {
    MAP_MOUSE_CURSOR_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn take_map_drag_step() -> Option<MapDragStep> {
    lock(&MAP_DRAG_STEP).take()
}

pub fn take_map_zoom_wheel_delta() -> i32 {
    MAP_ZOOM_WHEEL_DELTA.swap(0, Ordering::AcqRel)
}

pub fn mouse_captured() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

/// True when `WM_INPUT` should be read: either during captured gameplay or in the
/// title's own map/pause menus (so map drag/zoom works without interfering with F10).
pub(crate) fn wants_raw_input() -> bool {
    mouse_captured()
        || (native_mouse_enabled()
            && focused()
            && mousehook::is_menu_or_paused()
            && !crate::settings::is_open())
}

fn clear_camera_motion() {
    let mut latch = lock(&BLEND_LATCH);
    CAMERA_DX.store(0, Ordering::Relaxed);
    CAMERA_DY.store(0, Ordering::Relaxed);
    *latch = (0, 0, 0, 0);
}

fn right_stick_mouse_active() -> bool {
    stick_mode_on() || lock(&DRAG_STICK).2
}

/// Motion since the last look call, also used by an overlapping second camera.
pub(crate) fn take_mouse_delta_for_block(block: usize, wheel: bool) -> (i32, i32) {
    let now = now_us();
    let last = LAST_LOOK_PULL_US.swap(now, Ordering::Relaxed);
    if !mouse_captured() || wheel || right_stick_mouse_active() {
        clear_camera_motion();
        return (0, 0);
    }
    let mut latch = lock(&BLEND_LATCH);
    let (last_block, last_us, last_dx, last_dy) = *latch;
    if block != 0
        && last_block != 0
        && block != last_block
        && now.saturating_sub(last_us) < CAMERA_BLEND_US
    {
        return (last_dx, last_dy);
    }
    let dx = CAMERA_DX.swap(0, Ordering::AcqRel);
    let dy = CAMERA_DY.swap(0, Ordering::AcqRel);
    // Discard any motion gathered while the look camera was paused.
    let (dx, dy) = if last == 0 || now.saturating_sub(last) >= CAMERA_LIVE_US {
        (0, 0)
    } else {
        (dx, dy)
    };
    *latch = (block, now, dx, dy);
    (dx, dy)
}

/// Asks for raw mouse input on the title's window (its own thread).
pub(crate) fn register_raw_mouse(hwnd: HWND) {
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RegisterRawInputDevices};
    if !native_mouse_allowed() || hwnd.is_null() {
        return;
    }
    // SAFETY: a plain query.
    if !unsafe { wm::GetParent(hwnd) }.is_null() {
        return;
    }
    GAME_HWND.store(hwnd as usize, Ordering::Relaxed);
    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x02,
        dwFlags: 0,
        hwndTarget: hwnd,
    };
    // SAFETY: one valid entry for `hwnd`.
    if unsafe { RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
        tracing::warn!(error = %std::io::Error::last_os_error(), "mouse and keyboard: RegisterRawInputDevices failed");
    } else {
        tracing::info!("mouse and keyboard: raw mouse input on the title's window");
    }
}

/// `WM_INPUT`: the mouse's motion, while captured.
pub(crate) fn on_raw_input(lparam: isize) {
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTHEADER, RID_INPUT,
        RIM_TYPEMOUSE,
    };
    let mut buf = [0u64; 8];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: a buffer large enough for a mouse's `RAWINPUT` (48 bytes).
    let read = unsafe {
        GetRawInputData(
            lparam as HRAWINPUT,
            RID_INPUT,
            buf.as_mut_ptr().cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || (read as usize) < size_of::<RAWINPUTHEADER>() {
        return;
    }
    // SAFETY: 8-byte aligned, holds at least the header.
    let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
    if raw.header.dwType != RIM_TYPEMOUSE {
        return;
    }
    // SAFETY: a mouse's data.
    let mouse = unsafe { &raw.data.mouse };
    // Absolute pointers (tablets, remote desktop) give positions, not motion: left out.
    // Clamp per-packet deltas to prevent 360-degree camera snaps after alt-tab / DPI spikes.
    if (mouse.usFlags & MOUSE_MOVE_ABSOLUTE) == 0 {
        let dx = mouse.lLastX.clamp(-500, 500);
        let dy = mouse.lLastY.clamp(-500, 500);
        RAW_DX.fetch_add(dx, Ordering::Relaxed);
        RAW_DY.fetch_add(dy, Ordering::Relaxed);
        if mouse_captured() && !right_stick_mouse_active() {
            CAMERA_DX.fetch_add(dx, Ordering::Relaxed);
            CAMERA_DY.fetch_add(dy, Ordering::Relaxed);
        }
    }
}

/// Keeps the cursor inside the window's client area (1 px in).
pub(crate) fn refresh_cursor_clip(hwnd: HWND) {
    if !mouse_captured() || hwnd.is_null() {
        return;
    }
    let mut rect = RECT::default();
    // SAFETY: plain queries on a live window.
    unsafe {
        if wm::GetClientRect(hwnd, &mut rect) == 0 {
            return;
        }
        let mut tl = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut br = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        if ClientToScreen(hwnd, &mut tl) == 0 || ClientToScreen(hwnd, &mut br) == 0 {
            return;
        }
        if br.x - tl.x > 4 && br.y - tl.y > 4 {
            tl.x += 1;
            tl.y += 1;
            br.x -= 1;
            br.y -= 1;
        }
        wm::ClipCursor(&RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        });
    }
}

/// Asks the window's thread to set its cursor again (hidden while captured).
fn notify_window_cursor(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: a posted message to a window of ours.
    unsafe {
        wm::PostMessageW(
            hwnd,
            wm::WM_SETCURSOR,
            hwnd as usize,
            (wm::HTCLIENT as isize) | ((wm::WM_MOUSEMOVE as isize) << 16),
        );
    }
}

/// Takes the mouse or lets it go.
fn apply_capture(capture: bool) {
    let capture = capture && native_mouse_enabled();
    if CAPTURED.swap(capture, Ordering::SeqCst) == capture {
        return;
    }
    let start = std::time::Instant::now();
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    clear_camera_motion();
    let cleared = start.elapsed();
    let hwnd = GAME_HWND.load(Ordering::Relaxed) as HWND;
    if capture {
        // Buttons already down (the click that took it) stay the player's own.
        SWALLOWED.store(LATCHED.load(Ordering::Relaxed), Ordering::Relaxed);
        refresh_cursor_clip(hwnd);
        tracing::info!("mouse and keyboard: mouse captured");
    } else {
        SWALLOWED.store(0, Ordering::Relaxed);
        // SAFETY: lets the cursor go.
        unsafe { wm::ClipCursor(std::ptr::null()) };
        tracing::info!(
            cause = mousehook::menu_or_paused_cause(),
            "mouse and keyboard: mouse let go"
        );
    }
    notify_window_cursor(hwnd);
    tracing::info!(
        "capture change active={capture} tid={} clear_ms={:.3} total_ms={:.3}",
        // SAFETY: no arguments or preconditions.
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
        cleared.as_secs_f64() * 1000., start.elapsed().as_secs_f64() * 1000.
    );
}

fn focused() -> bool {
    let hwnd = GAME_HWND.load(Ordering::Relaxed);
    // SAFETY: a plain query.
    hwnd != 0 && unsafe { wm::GetForegroundWindow() } as usize == hwnd
}

fn client_xy_and_raw_norm(hwnd: HWND, lparam: isize) -> Option<(i32, i32, [f32; 2])> {
    if hwnd.is_null() {
        return None;
    }
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    let mut rect = RECT::default();
    if unsafe { wm::GetClientRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return None;
    }
    let raw_nx = (x - rect.left) as f32 / w as f32;
    let raw_ny = (y - rect.top) as f32 / h as f32;
    Some((x, y, [raw_nx, raw_ny]))
}

/// Updates UI cursor from `(x, y, raw_norm)`. Returns `true` if client `(x, y)` changed.
fn update_cursor_from_client(x: i32, y: i32, raw_norm: [f32; 2]) -> bool {
    let changed = {
        let mut last = lock(&LAST_UI_CLIENT_XY);
        let c = *last != Some((x, y));
        *last = Some((x, y));
        c
    };
    let nx = raw_norm[0].clamp(0.0, 1.0);
    let ny = raw_norm[1].clamp(0.0, 1.0);
    UI_CURSOR_NX_BITS.store(nx.to_bits(), Ordering::Relaxed);
    UI_CURSOR_NY_BITS.store(ny.to_bits(), Ordering::Relaxed);
    if changed {
        MENU_HOVER_SEQ.fetch_add(1, Ordering::Release);
    }
    changed
}

/// The window's mouse button messages (the title's thread). Returns true
/// for a click the title is not to see: the one that takes the mouse back.
pub(crate) fn on_button(hwnd: HWND, message: u32, lparam: isize) -> bool {
    let (bit, down) = match message {
        wm::WM_LBUTTONDOWN => (1 << 1, true),
        wm::WM_LBUTTONUP => (1 << 1, false),
        wm::WM_RBUTTONDOWN => (1 << 2, true),
        wm::WM_RBUTTONUP => (1 << 2, false),
        wm::WM_MBUTTONDOWN => (1 << 4, true),
        wm::WM_MBUTTONUP => (1 << 4, false),
        _ => return false,
    };
    if down {
        LATCHED.fetch_or(bit, Ordering::Relaxed);
    } else {
        LATCHED.fetch_and(!bit, Ordering::Relaxed);
        SWALLOWED.fetch_and(!bit, Ordering::Relaxed);
    }
    // A left click in the window while the player let the mouse go takes it back.
    if message == wm::WM_LBUTTONDOWN && !mouse_captured() && !USER_WANTS.load(Ordering::Relaxed) {
        USER_WANTS.store(true, Ordering::Relaxed);
        return true;
    }
    // Map / Pause Menu interactions when uncaptured (not F10 overlay):
    if !mouse_captured() && wants_raw_input() {
        let in_map = mousehook::is_map_active();
        let coords = client_xy_and_raw_norm(hwnd, lparam);
        let moved_on_click = coords
            .map(|(x, y, norm)| update_cursor_from_client(x, y, norm))
            .unwrap_or(false);

        if in_map {
            MAP_MOUSE_CURSOR_ACTIVE.store(true, Ordering::Relaxed);
            match message {
                wm::WM_LBUTTONDOWN => {
                    MENU_DRAG_DIST.store(0, Ordering::Relaxed);
                    RAW_DX.store(0, Ordering::Relaxed);
                    RAW_DY.store(0, Ordering::Relaxed);
                    if let Some((x, y, norm)) = coords {
                        let mut tr = lock(&MAP_DRAG_TRACKER);
                        tr.lmb_down = true;
                        tr.lmb_dragged = false;
                        tr.lmb_origin = (x, y);
                        tr.lmb_last = (x, y);
                        tr.lmb_origin_norm = norm;
                        tr.lmb_last_norm = norm;
                    }
                }
                wm::WM_LBUTTONUP => {
                    let (was_down, was_dragged) = {
                        let mut tr = lock(&MAP_DRAG_TRACKER);
                        let d = std::mem::replace(&mut tr.lmb_down, false);
                        let dr = std::mem::replace(&mut tr.lmb_dragged, false);
                        (d, dr)
                    };
                    if was_down && !was_dragged && MENU_DRAG_DIST.load(Ordering::Relaxed) < 12 {
                        push_ui_pulse(A, false);
                    }
                }
                wm::WM_MBUTTONDOWN => {
                    if let Some((x, y, norm)) = coords {
                        let mut tr = lock(&MAP_DRAG_TRACKER);
                        tr.mmb_down = true;
                        tr.mmb_dragged = false;
                        tr.mmb_origin = (x, y);
                        tr.mmb_last = (x, y);
                        tr.mmb_origin_norm = norm;
                        tr.mmb_last_norm = norm;
                    }
                }
                wm::WM_MBUTTONUP => {
                    let (was_down, was_dragged) = {
                        let mut tr = lock(&MAP_DRAG_TRACKER);
                        let d = std::mem::replace(&mut tr.mmb_down, false);
                        let dr = std::mem::replace(&mut tr.mmb_dragged, false);
                        (d, dr)
                    };
                    if was_down && !was_dragged {
                        push_ui_pulse(X, false);
                    }
                }
                wm::WM_RBUTTONDOWN => {
                    push_ui_pulse(B, false);
                }
                _ => {}
            }
        } else {
            // Pause Menu / Settings / Load / Shops:
            match message {
                wm::WM_LBUTTONDOWN => {
                    MENU_DRAG_DIST.store(0, Ordering::Relaxed);
                    // Confirm hovered item immediately (or 1 engine tick after hover update on flick-click).
                    push_ui_pulse(A, moved_on_click);
                }
                wm::WM_RBUTTONDOWN => {
                    push_ui_pulse(B, false);
                }
                wm::WM_MBUTTONDOWN => {
                    // Middle-click cycles `< Low / Medium / High >` setting choices right!
                    push_ui_pulse(RIGHT, moved_on_click);
                }
                _ => {}
            }
        }
    }
    false
}

/// Side mouse buttons (Mouse4 = X1, Mouse5 = X2).
pub(crate) fn on_xbutton(message: u32, wparam: usize) {
    let xbtn = ((wparam >> 16) & 0xffff) as u16;
    let bit = match xbtn {
        1 => 1u32 << 5, // Mouse4
        2 => 1u32 << 6, // Mouse5
        _ => return,
    };
    if message == wm::WM_XBUTTONDOWN {
        LATCHED.fetch_or(bit, Ordering::Relaxed);
        // In Pause Menu / Map: Mouse4 = LB (prev tab), Mouse5 = RB (next tab).
        if !mouse_captured() && wants_raw_input() {
            push_ui_pulse(if xbtn == 1 { LEFT_SHOULDER } else { RIGHT_SHOULDER }, false);
        }
    } else {
        LATCHED.fetch_and(!bit, Ordering::Relaxed);
        SWALLOWED.fetch_and(!bit, Ordering::Relaxed);
    }
}

/// Mouse wheel scroll (`WM_MOUSEWHEEL`):
/// - World Map: native cursor-pivot zoom (`MAP_ZOOM_WHEEL_DELTA`)
/// - Pause Menu: plain wheel scrolls list Up/Down (`UP`/`DOWN`); Shift+Wheel cycles `< Left / Right >`!
/// - Gameplay: scope zoom while aiming.
pub(crate) fn on_wheel(wparam: usize) {
    let delta = ((wparam >> 16) as u16) as i16;
    if delta == 0 {
        return;
    }
    if !mouse_captured() && wants_raw_input() {
        if mousehook::is_map_active() && mousehook::map_zoom_hook_active() {
            MAP_MOUSE_CURSOR_ACTIVE.store(true, Ordering::Relaxed);
            MAP_ZOOM_WHEEL_DELTA.fetch_add(i32::from(delta), Ordering::Relaxed);
            return;
        }
        let mk_shift = (wparam & 0x0004) != 0; // MK_SHIFT
        if mk_shift && !mousehook::is_map_active() {
            push_ui_pulse(if delta > 0 { RIGHT } else { LEFT }, false);
            return;
        }
        if !mousehook::is_map_active() {
            let notches = (i32::from(delta) / 120).clamp(-8, 8);
            let step = if notches != 0 { notches } else if delta > 0 { 1 } else { -1 };
            let mut q = lock(&UI_WHEEL_QUEUE);
            q.0 = (q.0 + step).clamp(-12, 12);
            return;
        }
    }
    WHEEL_DELTA.fetch_add(i32::from(delta), Ordering::Relaxed);
}

/// `WM_MOUSEMOVE` in uncaptured menu/map mode: updates normalized `[0..1, 0..1]` client cursor
/// coordinates for `UI_SCREENS_LOOP` hover-to-select AND native 1:1 World Map cursor & drag.
pub(crate) fn on_mouse_move(hwnd: HWND, lparam: isize) {
    let Some((x, y, raw_norm)) = client_xy_and_raw_norm(hwnd, lparam) else {
        return;
    };
    let changed = update_cursor_from_client(x, y, raw_norm);
    if !changed {
        return;
    }
    if mousehook::is_map_active() {
        MAP_MOUSE_CURSOR_ACTIVE.store(true, Ordering::Relaxed);
        const DRAG_THRESH_SQ: i32 = 25; // 5 px
        let mut tr = lock(&MAP_DRAG_TRACKER);
        let mut dx = 0;
        let mut dy = 0;
        let mut prev_norm = raw_norm;
        let mut dragged_now = false;

        if tr.lmb_down {
            if !tr.lmb_dragged {
                let ddx = x - tr.lmb_origin.0;
                let ddy = y - tr.lmb_origin.1;
                if ddx * ddx + ddy * ddy >= DRAG_THRESH_SQ {
                    tr.lmb_dragged = true;
                    tr.lmb_last = (x, y);
                    dx = ddx;
                    dy = ddy;
                    prev_norm = tr.lmb_origin_norm;
                    tr.lmb_last_norm = raw_norm;
                    dragged_now = true;
                }
            } else {
                dx = x - tr.lmb_last.0;
                dy = y - tr.lmb_last.1;
                tr.lmb_last = (x, y);
                prev_norm = tr.lmb_last_norm;
                tr.lmb_last_norm = raw_norm;
                dragged_now = true;
            }
        } else if tr.mmb_down {
            if !tr.mmb_dragged {
                let ddx = x - tr.mmb_origin.0;
                let ddy = y - tr.mmb_origin.1;
                if ddx * ddx + ddy * ddy >= DRAG_THRESH_SQ {
                    tr.mmb_dragged = true;
                    tr.mmb_last = (x, y);
                    dx = ddx;
                    dy = ddy;
                    prev_norm = tr.mmb_origin_norm;
                    tr.mmb_last_norm = raw_norm;
                    dragged_now = true;
                }
            } else {
                dx = x - tr.mmb_last.0;
                dy = y - tr.mmb_last.1;
                tr.mmb_last = (x, y);
                prev_norm = tr.mmb_last_norm;
                tr.mmb_last_norm = raw_norm;
                dragged_now = true;
            }
        }
        drop(tr);

        if dragged_now && (dx != 0 || dy != 0) && mousehook::map_drag_hook_active() {
            let mut slot = lock(&MAP_DRAG_STEP);
            match slot.as_mut() {
                Some(existing) => {
                    existing.cur_norm = raw_norm;
                    existing.dx_px += dx;
                    existing.dy_px += dy;
                }
                None => {
                    *slot = Some(MapDragStep {
                        prev_norm,
                        cur_norm: raw_norm,
                        dx_px: dx,
                        dy_px: dy,
                    });
                }
            }
        }
    }
}

/// Returns the latest normalized `[nx, ny]` cursor position once per actual mouse movement.
pub fn take_menu_hover_cursor_if_moved() -> Option<[f32; 2]> {
    let seq = MENU_HOVER_SEQ.load(Ordering::Acquire);
    if seq == 0 || seq == MENU_HOVER_CONSUMED_SEQ.load(Ordering::Relaxed) {
        return None;
    }
    MENU_HOVER_CONSUMED_SEQ.store(seq, Ordering::Relaxed);
    Some([
        f32::from_bits(UI_CURSOR_NX_BITS.load(Ordering::Relaxed)),
        f32::from_bits(UI_CURSOR_NY_BITS.load(Ordering::Relaxed)),
    ])
}

/// True while dragging LMB/MMB across the map (suppresses hover churn during drag).
pub fn is_menu_dragging() -> bool {
    if mouse_captured() {
        return false;
    }
    let tr = lock(&MAP_DRAG_TRACKER);
    tr.lmb_dragged || tr.mmb_dragged || MENU_DRAG_DIST.load(Ordering::Relaxed) >= 12
}

/// The window lost the focus: no button-up messages are coming.
pub(crate) fn on_focus_lost() {
    LATCHED.store(0, Ordering::Relaxed);
    WHEEL_DELTA.store(0, Ordering::Relaxed);
    MAP_ZOOM_WHEEL_DELTA.store(0, Ordering::Relaxed);
    MENU_DRAG_DIST.store(0, Ordering::Relaxed);
    MAP_MOUSE_CURSOR_ACTIVE.store(false, Ordering::Relaxed);
    *lock(&LAST_UI_CLIENT_XY) = None;
    *lock(&MAP_DRAG_TRACKER) = MapDragTracker::default();
    *lock(&MAP_DRAG_STEP) = None;
    lock(&UI_PULSES).clear();
    *lock(&UI_WHEEL_QUEUE) = (0, 0, false, 0, 0);
    {
        let mut vel = lock(&STICK_VEL);
        vel.0 = 0.0;
        vel.1 = 0.0;
    }
    {
        let mut d = lock(&DRAG_STICK);
        *d = (0.0, 0.0, false);
    }
    apply_capture(false);
}

/// F6: let the mouse go, or take it back.
pub(crate) fn toggle_capture() {
    let wants = !USER_WANTS.load(Ordering::Relaxed);
    USER_WANTS.store(wants, Ordering::Relaxed);
    tracing::info!(wants, "mouse and keyboard: F6");
}

/// F5: toggle direct Right-Stick mouse mode for minigames (boat washing, pool, etc.).
pub(crate) fn toggle_stick_mode() {
    let on = !stick_mode_on();
    set_stick_mode(on);
    tracing::info!(on, "mouse and keyboard: F5 minigame stick mode");
}

/// The mouse buttons as the pad, by seat, weapon wheel, map pan/zoom/click,
/// virtual stick drag (Alt / Mouse4 / Mouse5), and automatic minigame right-stick fallback.
fn mouse_pad(seat: VehicleSeat, keys: &[KeyState]) -> PadState {
    let mut pad = PadState::default();
    let now = now_us();

    // Consume scroll wheel into a clean 90 ms pulse per detent.
    let wdelta = WHEEL_DELTA.swap(0, Ordering::AcqRel);
    if wdelta != 0 {
        WHEEL_PULSE_DIR.store(if wdelta > 0 { 1 } else { -1 }, Ordering::Relaxed);
        WHEEL_PULSE_UNTIL_US.store(now + 90_000, Ordering::Relaxed);
    }
    let wheel_dir = if now < WHEEL_PULSE_UNTIL_US.load(Ordering::Relaxed) {
        WHEEL_PULSE_DIR.load(Ordering::Relaxed)
    } else {
        0
    };

    // --- Map & Pause Menu mode (uncaptured, game focused, F10 closed) ---
    if !mouse_captured() {
        if wants_raw_input() {
            let in_map = mousehook::is_map_active();
            let held = LATCHED.load(Ordering::Relaxed);
            let lmb = (held & (1 << 1)) != 0;
            let dx = RAW_DX.swap(0, Ordering::AcqRel);
            let dy = RAW_DY.swap(0, Ordering::AcqRel);

            // Stick-pan fallback only when on map AND native 1:1 map drag hook isn't active.
            let mut vel = lock(&STICK_VEL);
            let dt = ((now.saturating_sub(vel.2)) as f32 * 1e-6).clamp(0.001, 0.05);
            let decay = (-dt * 18.0).exp();
            if in_map && lmb && !mousehook::map_drag_hook_active() {
                MENU_DRAG_DIST.fetch_add(dx.abs() + dy.abs(), Ordering::Relaxed);
                let gain = 0.055;
                vel.0 = (vel.0 * decay + dx as f32 * gain).clamp(-1.0, 1.0);
                vel.1 = (vel.1 * decay - dy as f32 * gain).clamp(-1.0, 1.0);
                pad.left_x = vel.0;
                pad.left_y = vel.1;
            } else {
                vel.0 = 0.0;
                vel.1 = 0.0;
            }
            vel.2 = now;
            drop(vel);

            // Engine-frame-aware button pulses (never dropped at low FPS; flick-click waits 1 tick for hover).
            {
                let mut pulses = lock(&UI_PULSES);
                let cur_eng = mousehook::engine_time_ms();
                for p in pulses.iter_mut() {
                    if p.wait_first_tick {
                        if ui_phase_elapsed(p.start_us, p.start_engine_ms, 14_000, 1) {
                            p.wait_first_tick = false;
                            p.start_us = now;
                            p.start_engine_ms = cur_eng;
                            pad.buttons |= p.button;
                        }
                    } else {
                        pad.buttons |= p.button;
                    }
                }
                pulses.retain(|p| {
                    p.wait_first_tick || !ui_phase_elapsed(p.start_us, p.start_engine_ms, 55_000, 2)
                });
            }

            // While LMB is held in Pause Menu (after any flick-click hover tick), hold A like Darner.
            if !in_map && lmb {
                let waiting_hover = lock(&UI_PULSES).iter().any(|p| p.button == A && p.wait_first_tick);
                if !waiting_hover {
                    pad.buttons |= A;
                }
            }

            // Queued menu scroll-wheel notches (UP / DOWN with clean 1-frame release gap between steps).
            if !in_map {
                let mut q = lock(&UI_WHEEL_QUEUE);
                let cur_eng = mousehook::engine_time_ms();
                if q.1 != 0 {
                    if !q.2 {
                        // Active pulse phase
                        if ui_phase_elapsed(q.3, q.4, 32_000, 1) {
                            q.2 = true;
                            q.3 = now;
                            q.4 = cur_eng;
                        } else {
                            pad.buttons |= if q.1 > 0 { UP } else { DOWN };
                        }
                    } else if ui_phase_elapsed(q.3, q.4, 20_000, 1) {
                        // Gap finished
                        q.1 = 0;
                        q.2 = false;
                    }
                }
                if q.1 == 0 && q.0 != 0 {
                    let dir = if q.0 > 0 { 1 } else { -1 };
                    q.0 -= dir;
                    q.1 = dir;
                    q.2 = false;
                    q.3 = now;
                    q.4 = cur_eng;
                    pad.buttons |= if dir > 0 { UP } else { DOWN };
                }
            } else if !mousehook::map_zoom_hook_active() {
                // Fallback trigger zoom only if native cursor-pivot zoom hook wasn't placed.
                if wheel_dir > 0 {
                    pad.right_trigger = 1.0;
                } else if wheel_dir < 0 {
                    pad.left_trigger = 1.0;
                }
            }
        } else {
            MAP_MOUSE_CURSOR_ACTIVE.store(false, Ordering::Relaxed);
        }
        return pad;
    }
    if MAP_MOUSE_CURSOR_ACTIVE.load(Ordering::Relaxed) {
        MAP_MOUSE_CURSOR_ACTIVE.store(false, Ordering::Relaxed);
    }

    let wheel = mousehook::refresh_radial_wheel_cache();
    {
        let mut w = lock(&WHEEL);
        if wheel {
            let (dx, dy) = (
                RAW_DX.swap(0, Ordering::AcqRel),
                RAW_DY.swap(0, Ordering::AcqRel),
            );
            let (mut x, mut y) = (w.0 + dx as f32 * *WHEEL_SENS, w.1 - dy as f32 * *WHEEL_SENS);
            let len = (x * x + y * y).sqrt();
            if len > 1.0 {
                (x, y) = (x / len, y / len);
            }
            *w = (x, y, true);
            if len >= WHEEL_DEADZONE {
                // Pushed all the way toward the sector.
                (pad.right_x, pad.right_y) = (x / len, y / len);
            }
        } else if w.2 {
            // The wheel closed: what the mouse did on it does not turn the camera.
            *w = (0.0, 0.0, false);
            RAW_DX.store(0, Ordering::Relaxed);
            RAW_DY.store(0, Ordering::Relaxed);
            clear_camera_motion();
        }
    }

    let held = LATCHED.load(Ordering::Relaxed) & !SWALLOWED.load(Ordering::Relaxed);
    let (lmb, rmb, mmb) = (held & 1 << 1 != 0, held & 1 << 2 != 0, held & 1 << 4 != 0);
    let (m4, m5) = (held & 1 << 5 != 0, held & 1 << 6 != 0);
    let alt_held = keys.iter().any(|k| matches!(k.virtual_key, 0x12 | 0xA4 | 0xA5));

    // --- Virtual Stick Drag: hold Alt / Mouse5 (Right Stick) or Mouse4 (Left Stick) ---
    // Ideal for pool cue pullback, lockpicking, dials, and precision stick puzzles.
    let rs_drag = !wheel && (alt_held || m5);
    let ls_drag = !wheel && !rs_drag && m4;
    if rs_drag || ls_drag {
        let (dx, dy) = (
            RAW_DX.swap(0, Ordering::AcqRel),
            RAW_DY.swap(0, Ordering::AcqRel),
        );
        let mut d = lock(&DRAG_STICK);
        let scale = 0.0045;
        let (mut x, mut y) = (d.0 + dx as f32 * scale, d.1 - dy as f32 * scale);
        let len = (x * x + y * y).sqrt();
        if len > 1.0 {
            (x, y) = (x / len, y / len);
        }
        *d = (x, y, true);
        if rs_drag {
            pad.right_x = x;
            pad.right_y = y;
        } else {
            pad.left_x = x;
            pad.left_y = y;
        }
    } else {
        let mut d = lock(&DRAG_STICK);
        if d.2 {
            *d = (0.0, 0.0, false);
            RAW_DX.store(0, Ordering::Relaxed);
            RAW_DY.store(0, Ordering::Relaxed);
            clear_camera_motion();
        }
        drop(d);
        // --- F5 Minigame Stick Mode OR Automatic Minigame Mouse -> Right Stick Fallback ---
        // In F5 mode, `look_pull` is bypassed so moving the mouse directly drives the right stick
        // (pressure washer, pool cue, turrets, etc.). Hold Mouse4 to drive left stick instead.
        let stick_mode = STICK_MODE.load(Ordering::Relaxed);
        let last_look = LAST_LOOK_PULL_US.load(Ordering::Relaxed);
        if !wheel {
            let (dx, dy) = (
                RAW_DX.swap(0, Ordering::AcqRel),
                RAW_DY.swap(0, Ordering::AcqRel),
            );
            if stick_mode || last_look == 0 || now.saturating_sub(last_look) >= CAMERA_LIVE_US {
                let mut vel = lock(&STICK_VEL);
                let dt = ((now.saturating_sub(vel.2)) as f32 * 1e-6).clamp(0.001, 0.05);
                let decay = (-dt * 12.0).exp();
                let gain = 0.065
                    * stick_mouse_sens()
                    * (mouse_sensitivity() / DEFAULT_MOUSE_SENS).clamp(0.4, 2.5);
                let sy = if mouse_invert_y() { 1.0 } else { -1.0 };
                vel.0 = (vel.0 * decay + dx as f32 * gain).clamp(-1.0, 1.0);
                vel.1 = (vel.1 * decay + dy as f32 * gain * sy).clamp(-1.0, 1.0);
                vel.2 = now;
                if vel.0.abs() > 0.015 {
                    pad.right_x = vel.0;
                }
                if vel.1.abs() > 0.015 {
                    pad.right_y = vel.1;
                }
            }
        }
    }

    if mmb {
        pad.buttons |= RIGHT_STICK;
    }
    if seat == VehicleSeat::Driver {
        // Hotfix (v4.6.4.1): Do NOT map RMB -> LEFT_SHOULDER while driving.
        // Holding LB opens the radial weapon selector (`hud_quick_select`), which
        // flips `wheel = true`, immediately releasing LB on the next poll and
        // causing the weapon wheel to rapidly flicker open/closed while RMB is held.
        // Use Tab (bound to LB) to open the weapon wheel cleanly.
        if !wheel && lmb {
            pad.buttons |= RIGHT_SHOULDER;
        }
    } else {
        pad.left_trigger = if rmb { 1.0 } else { 0.0 };
        pad.right_trigger = if lmb { 1.0 } else { 0.0 };
        // Scope zoom while aiming (RMB held) with mouse wheel.
        if rmb && wheel_dir != 0 {
            pad.buttons |= if wheel_dir > 0 { UP } else { DOWN };
        }
    }
    pad
}

/// One poll's stand-in pad from the keys and the mouse; also takes the mouse
/// or lets it go for what is on the screen.
pub(super) fn pad(keys: &[KeyState]) -> PadState {
    let in_menu = mousehook::is_menu_or_paused() || crate::settings::is_open();
    apply_capture(USER_WANTS.load(Ordering::Relaxed) && focused() && !in_menu);
    let seat = mousehook::vehicle_seat();
    let k = stand_in_pad(keys, seat);
    let m = mouse_pad(seat, keys);
    let further = |a: f32, b: f32| if b.abs() > a.abs() { b } else { a };
    PadState {
        buttons: k.buttons | m.buttons,
        left_trigger: further(k.left_trigger, m.left_trigger),
        right_trigger: further(k.right_trigger, m.right_trigger),
        left_x: further(k.left_x, m.left_x),
        left_y: further(k.left_y, m.left_y),
        right_x: further(k.right_x, m.right_x),
        right_y: further(k.right_y, m.right_y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_with_a_byte_order_mark_are_read() {
        let with = format!("\u{feff}{DEFAULT_BINDINGS}");
        let a = parse(&with).expect("read with a byte-order mark");
        let b = parse(DEFAULT_BINDINGS).expect("the defaults");
        assert_eq!(a.buttons.len(), b.buttons.len());
    }

    fn held(vks: &[u8]) -> Vec<KeyState> {
        vks.iter()
            .map(|&vk| KeyState {
                virtual_key: vk,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn darners_default_file_parses() {
        let b = parse(DEFAULT_BINDINGS).unwrap();
        assert!(b.buttons.contains(&(0x20, X)));
        assert_eq!(b.axes[5], vec![b'W']);
    }

    #[test]
    fn a_bound_key_drives_only_its_binding() {
        // Space is A in the table and X in the file: X alone.
        let pad = stand_in_pad(&held(&[0x20]), VehicleSeat::None);
        assert_eq!(pad.buttons, X);
    }

    #[test]
    fn azerty_keys_match_bindings_by_place_only() {
        let key = |scan_code, vk: u8| KeyState { scan_code, virtual_key: vk, ..Default::default() };
        // AZERTY: printed Q at the US A place, printed A at the US Q place.
        assert!(binding_held(b'A', &key(0x1E, b'Q')));
        assert!(!binding_held(b'Q', &key(0x1E, b'Q')));
        assert!(binding_held(b'Q', &key(0x10, b'A')));
        // A letter outside the places goes by what the layout prints; Shift either side.
        assert!(binding_held(b'M', &key(0x27, b'M')));
        assert!(binding_held(0x10, &key(0x2A, 0xA0)));
    }

    fn scanned(scan_code: u32, virtual_key: u8) -> KeyState {
        KeyState { scan_code, virtual_key, ..Default::default() }
    }

    #[test]
    fn merged_bindings_replace_axes_and_suppress_other_fallbacks() {
        let b = parse("RT = Mouse1, X\nMoveUp = E").unwrap();
        let x = [scanned(0x2D, b'X')];
        let e = [scanned(0x12, b'E')];
        let w = [scanned(0x11, b'W')];
        let c = [scanned(0x2E, b'C')];

        let shot = merged_pad(&x, &b, false);
        assert_eq!((shot.buttons, shot.right_trigger), (0, 1.0));
        let walk = merged_pad(&e, &b, false);
        assert_eq!((walk.buttons, walk.left_y, walk.right_trigger), (0, 1.0, 0.0));
        assert_eq!(merged_pad(&w, &b, false).left_y, 0.0);
        assert_eq!(merged_pad(&c, &b, false).right_trigger, 0.0);
        let drive = merged_pad(&e, &b, true);
        assert_eq!((drive.left_y, drive.right_trigger), (0.0, 1.0));
    }

    #[test]
    fn mouse_only_axes_keep_keyboard_fallbacks_and_driving_pitch() {
        let b = parse("LT = Mouse2\nRT = Mouse1\nLS = Shift").unwrap();
        let camera_up = [scanned(0x17, b'I')];
        let aim = [scanned(0x2C, b'Z')];
        let shoot = [scanned(0x2E, b'C')];
        let pitch_up = [scanned(0x2A, 0xA0)];
        assert_eq!(merged_pad(&camera_up, &b, false).right_y, 1.0);
        assert_eq!(merged_pad(&aim, &b, false).left_trigger, 1.0);
        assert_eq!(merged_pad(&shoot, &b, false).right_trigger, 1.0);
        assert_eq!(merged_pad(&pitch_up, &b, true).left_y, 1.0);
    }

    #[test]
    fn driving_w_is_the_throttle() {
        let w = [KeyState {
            scan_code: 0x11,
            virtual_key: b'W',
            ..Default::default()
        }];
        let on_foot = stand_in_pad(&w, VehicleSeat::None);
        assert_eq!((on_foot.left_y, on_foot.right_trigger), (1.0, 0.0));
        let driving = stand_in_pad(&w, VehicleSeat::Driver);
        assert_eq!((driving.left_y, driving.right_trigger), (0.0, 1.0));
    }
}
