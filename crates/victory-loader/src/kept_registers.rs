//! mac, a test alone, for the native ARM64 build of the program (ARM64EC): what a call from x86-64 code into a native
//! function must keep, whoever wrote the entry thunk it goes through (the compiler, or
//! tools/macos/arm64ec-entry-thunks.py when the program is linked with VICTORY_ENTRY_THUNKS=own).
//!
//! x86-64 code may count on xmm6 to xmm15 whole after a call. Native code keeps the low halves of v8 to v15 alone, so
//! the thunk saves v6 to v15 whole and brings them back. The routine below is x86-64 code (bytes in the native build,
//! `x86_blob/kept_registers.rs`): it fills xmm6 to xmm15 from a table, calls the function it is given, and writes
//! them to another table. The function it is given here spoils all ten, both halves, and walks the stack from where
//! it is: through the thunk, the routine and what called the routine, to the test.

use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureContext;
use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

/// Ten registers of 16 bytes.
type Ten = [u8; 160];
type Through = unsafe extern "C" fn(function: usize, given: *const Ten, found: *mut Ten);

// (The routine saves the caller's ten itself, as x86-64 code must; 0x20 bytes are the room its own call leaves.)
#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    "
    .globl victory_kept_through
    .def victory_kept_through; .scl 2; .type 32; .endef
    .seh_proc victory_kept_through
victory_kept_through:
    push rbx
    .seh_pushreg rbx
    sub rsp, 0xC0
    .seh_stackalloc 0xC0
    .seh_endprologue
    movups [rsp + 0x20], xmm6
    movups [rsp + 0x30], xmm7
    movups [rsp + 0x40], xmm8
    movups [rsp + 0x50], xmm9
    movups [rsp + 0x60], xmm10
    movups [rsp + 0x70], xmm11
    movups [rsp + 0x80], xmm12
    movups [rsp + 0x90], xmm13
    movups [rsp + 0xA0], xmm14
    movups [rsp + 0xB0], xmm15
    mov rbx, r8
    movups xmm6, [rdx]
    movups xmm7, [rdx + 0x10]
    movups xmm8, [rdx + 0x20]
    movups xmm9, [rdx + 0x30]
    movups xmm10, [rdx + 0x40]
    movups xmm11, [rdx + 0x50]
    movups xmm12, [rdx + 0x60]
    movups xmm13, [rdx + 0x70]
    movups xmm14, [rdx + 0x80]
    movups xmm15, [rdx + 0x90]
    call rcx
    movups [rbx], xmm6
    movups [rbx + 0x10], xmm7
    movups [rbx + 0x20], xmm8
    movups [rbx + 0x30], xmm9
    movups [rbx + 0x40], xmm10
    movups [rbx + 0x50], xmm11
    movups [rbx + 0x60], xmm12
    movups [rbx + 0x70], xmm13
    movups [rbx + 0x80], xmm14
    movups [rbx + 0x90], xmm15
    movups xmm6, [rsp + 0x20]
    movups xmm7, [rsp + 0x30]
    movups xmm8, [rsp + 0x40]
    movups xmm9, [rsp + 0x50]
    movups xmm10, [rsp + 0x60]
    movups xmm11, [rsp + 0x70]
    movups xmm12, [rsp + 0x80]
    movups xmm13, [rsp + 0x90]
    movups xmm14, [rsp + 0xA0]
    movups xmm15, [rsp + 0xB0]
    add rsp, 0xC0
    pop rbx
    ret
    .seh_endproc
    ",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn victory_kept_through(function: usize, given: *const Ten, found: *mut Ten);
}

/// The return addresses the last call of [`spoils`] found above itself.
static WALKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Writes over the ten registers, both halves of each, and notes the stack above it. (The compiler is told of the
/// ten, and keeps of them what a function of its build must: in the native build the low halves of v8 to v15.)
#[inline(never)]
extern "C" fn spoils() {
    // SAFETY: registers alone, named as written to.
    #[cfg(target_arch = "arm64ec")]
    unsafe {
        std::arch::asm!(
            "movi v6.16b, #0xA5", "movi v7.16b, #0xA5", "movi v8.16b, #0xA5", "movi v9.16b, #0xA5", "movi v10.16b, #0xA5",
            "movi v11.16b, #0xA5", "movi v12.16b, #0xA5", "movi v13.16b, #0xA5", "movi v14.16b, #0xA5", "movi v15.16b, #0xA5",
            out("v6") _, out("v7") _, out("v8") _, out("v9") _, out("v10") _,
            out("v11") _, out("v12") _, out("v13") _, out("v14") _, out("v15") _,
            options(nostack, nomem),
        );
    }
    // SAFETY: as above.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "pcmpeqd xmm6, xmm6", "pcmpeqd xmm7, xmm7", "pcmpeqd xmm8, xmm8", "pcmpeqd xmm9, xmm9", "pcmpeqd xmm10, xmm10",
            "pcmpeqd xmm11, xmm11", "pcmpeqd xmm12, xmm12", "pcmpeqd xmm13, xmm13", "pcmpeqd xmm14, xmm14", "pcmpeqd xmm15, xmm15",
            out("xmm6") _, out("xmm7") _, out("xmm8") _, out("xmm9") _, out("xmm10") _,
            out("xmm11") _, out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            options(nostack, nomem),
        );
    }
    let (mut low, mut high) = (0, 0);
    let mut frames = Vec::with_capacity(64);
    // SAFETY: this thread's own stack bounds and registers, into memory of this function.
    unsafe {
        GetCurrentThreadStackLimits(&mut low, &mut high);
        let mut context = crate::crash::Aligned16(std::mem::zeroed());
        RtlCaptureContext(&mut context.0);
        crate::crash::unwind_into(context.0, low, high, &mut frames);
    }
    *WALKED.lock().unwrap() = frames;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x86_blob::kept_registers::KEPT;

    /// The bytes are what the assembler makes of the text above.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_routine() {
        // SAFETY: the routine the assembler made, of this program.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(&KEPT, victory_kept_through as *const u8, &[]) }, Ok(47));
        assert!(!KEPT.unwind.is_empty());
    }

    /// x86-64 code calls a function of this build that spoils xmm6 to xmm15: after the call each is what it was,
    /// all 16 bytes of it. And the stack is walked from inside the function, through the routine to what called it.
    #[test]
    fn a_call_from_x86_64_code_keeps_xmm6_to_xmm15_and_the_stack_is_walked_through_it() {
        let placed = crate::x86_blob::place(&KEPT, &[]).expect("placed");
        let at = placed.at("victory_kept_through").expect("the routine");
        // SAFETY: the routine placed above, x86-64 code with that signature.
        let through: Through = unsafe { std::mem::transmute(at) };
        let mut given = [0u8; 160];
        for (i, byte) in given.iter_mut().enumerate() {
            // (Every byte of every register its own, 1 to 160: none is 0xA5 or 0xFF, which the function writes.)
            *byte = i as u8 + 1;
        }
        assert!(given.iter().all(|&b| b != 0xA5 && b != 0xFF));
        for round in 0..3 {
            let mut found = [0u8; 160];
            // SAFETY: two tables of ten registers, and a function that takes nothing.
            unsafe { through(spoils as extern "C" fn() as usize, &given, &mut found) };
            for register in 0..10 {
                let (was, is) = (&given[register * 16..][..16], &found[register * 16..][..16]);
                assert_eq!(is, was, "xmm{} after the call (round {round})", register + 6);
            }
        }
        let walked = WALKED.lock().unwrap().clone();
        // From the function that spoils: through the entry thunk (in the native build), the routine, and on to what
        // called the routine. (Until 27 December 2026 the native build's walk ended at the thunk: the commonest
        // thunks were mingw-w64's start-up object's, whose unwinding data the linker dropped;
        // tools/macos/arm64ec-mingw-link.sh says what is done about it.)
        let inside = |pc: u64| (at as u64..at as u64 + KEPT.code.len() as u64).contains(&pc);
        let routine = walked.iter().position(|&pc| inside(pc)).unwrap_or_else(|| panic!("no frame of the routine: {walked:x?}"));
        assert!(routine >= 1, "{walked:x?}");
        assert!(walked.len() > routine + 1 && !inside(walked[routine + 1]), "the walk ends in the routine: {walked:x?}");
    }
}
