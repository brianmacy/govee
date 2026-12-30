//! Keeps the reason for a crash through the restart that follows it, for the
//! event log: a board in its place has no cable to read it from.
//!
//! `build.rs` has the linker send ESP-IDF's calls of its panic handler here.

use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;

use esp_idf_svc::sys;

use crate::board::Board;

/// Marks a note as written, not left over from power-on.
const WRITTEN: u32 = 0x6372_6173;
/// Words of the stack to look through, and the most code addresses to keep.
const LOOK: usize = 512;
const KEEP: usize = 20;

/// The start of ESP-IDF's `panic_info_t` (esp_private/panic_internal.h).
#[repr(C)]
struct PanicInfo {
    core: c_int,
    exception: c_int,
    reason: *const c_char,
    description: *const c_char,
    details: *const c_void,
    state: *const c_void,
    addr: *const c_void,
    frame: *const Frame,
}

/// The start of ESP-IDF's `RvExcFrame`.
#[repr(C)]
struct Frame {
    pc: u32,
    ra: u32,
    sp: u32,
}

#[repr(C)]
struct Note {
    written: u32,
    free: u32,
    task: [u8; 16],
    reason: [u8; 100],
    code: [u32; KEEP],
}

/// This memory is not cleared by a restart.
#[unsafe(link_section = ".rtc_noinit.crash")]
static mut NOTE: MaybeUninit<Note> = MaybeUninit::uninit();

unsafe extern "C" {
    static g_panic_abort_details: *const c_char;
    fn __real_esp_panic_handler(info: *const PanicInfo);
}

/// Copy a C string, cut to fit; nothing if there is none.
///
/// # Safety
/// `from` is null or a C string.
#[inline(always)]
unsafe fn copy(to: &mut [u8], from: *const c_char) {
    for (i, byte) in to.iter_mut().enumerate() {
        // SAFETY: stops at the string's end.
        *byte = if from.is_null() {
            0
        } else {
            unsafe { from.add(i).read() }
        };
        if *byte == 0 {
            return;
        }
    }
}

/// Runs during a crash: no locks, no memory, nothing that could fail.
#[unsafe(no_mangle)]
#[unsafe(link_section = ".iram1.crash")]
unsafe extern "C" fn __wrap_esp_panic_handler(info: *const PanicInfo) {
    // SAFETY: ESP-IDF passes a valid `info`, and nothing else runs any more.
    unsafe {
        let note = &mut *(&raw mut NOTE).cast::<Note>();
        note.free = sys::esp_get_free_heap_size();
        copy(&mut note.task, sys::pcTaskGetName(std::ptr::null_mut()));
        let details = g_panic_abort_details;
        copy(
            &mut note.reason,
            if details.is_null() {
                (*info).reason
            } else {
                details
            },
        );
        note.code = [0; KEEP];
        if let Some(frame) = (*info).frame.as_ref() {
            note.code[0] = frame.pc;
            note.code[1] = frame.ra;
            let mut kept = 2;
            let stack = frame.sp as *const u32;
            for i in 0..LOOK {
                let word = stack.add(i).read_volatile();
                if kept < KEEP && (CODE.0..CODE.1).contains(&word) {
                    note.code[kept] = word;
                    kept += 1;
                }
            }
        }
        note.written = WRITTEN;
        __real_esp_panic_handler(info);
    }
}

/// Where code runs from flash on the ESP32-C6.
const CODE: (u32, u32) = (0x4200_0000, 0x4220_0000);

/// Note in the event log why the last run crashed, if it did.
pub fn report(board: &Board) {
    // SAFETY: only read at the start, before anything else could write it, and
    // every bit pattern is a valid `Note`.
    let note = unsafe { &mut *(&raw mut NOTE).cast::<Note>() };
    if note.written != WRITTEN {
        return;
    }
    note.written = 0;
    let text = |bytes: &[u8]| {
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    };
    let code: String = note
        .code
        .iter()
        .filter(|a| **a != 0)
        .map(|a| format!(" {a:x}"))
        .collect();
    board.failed(format!(
        "crashed in {}: {} ({} KB free; code{code})",
        text(&note.task),
        text(&note.reason),
        note.free / 1024
    ));
}
