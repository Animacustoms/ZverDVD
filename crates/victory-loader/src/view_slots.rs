//! mac: the two functions of the title's pool of single views, for `VICTORY_SLOT_RETURN` (off by default; build 1.0.2.1):
//! the return of a slot (+0x4FB0580) and the request for one (+0x55AC240). They are the only two that move the pool's list
//! after its making, and everything of the title's reaches them by a jump or a call. What stands in their place, and why,
//! is `victory_gpu::slot_return`'s.
//!
//! After larp and skuza-oss/vodka (`apps/larp/src/hooks.rs`, `view_pool_free`; GPL-3.0-or-later), changed: no bytes of the
//! build stored, the request too.

use crate::more_guards::Known;

/// The return, whole; the request, whole.
pub(crate) const KNOWN: [Known; 2] = [(TAKE_BACK, 0x58, 0x05EF_9B4F_8F41_7403), (GIVE, 0x68, 0xE12D_542F_81BA_17A3)];
const TAKE_BACK: usize = 0x4FB_0580;
const GIVE: usize = 0x55A_C240;

/// The whole instructions each begins with, and the displacement in them that is relative to where they stand: two there,
/// four here. No branch of either goes back to them.
#[cfg(windows)]
const ENTRY: usize = 10;
#[cfg(windows)]
const RELATIVE: [usize; 1] = [6];

/// What takes the place of the two, and where each is put as it was. Each answers in `rax`, as the title's does.
#[cfg(windows)]
pub struct Hooks {
    pub take_back: extern "system" fn(u64) -> u64,
    pub take_back_was: &'static std::sync::atomic::AtomicUsize,
    pub give: unsafe extern "system" fn(*mut u64) -> u64,
    pub give_was: &'static std::sync::atomic::AtomicUsize,
}

/// Puts `hooks` in place in the image of `size` bytes at `base`, or says why not.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn place(base: usize, size: usize, hooks: &Hooks) -> Result<(), String> {
    use crate::detour::detour;
    use crate::more_guards::{bytes, holds};
    // SAFETY: the caller's promise; the code is compared before a byte of it changes. The request first: its hook alone
    // does nothing but count.
    unsafe {
        holds(&KNOWN, base, size)?;
        let [take_back, give] = [base + TAKE_BACK, base + GIVE];
        detour(give, &bytes::<ENTRY>(give), &RELATIVE, hooks.give as *const () as usize, hooks.give_was)
            .and_then(|()| detour(take_back, &bytes::<ENTRY>(take_back), &RELATIVE, hooks.take_back as *const () as usize, hooks.take_back_was))
            .map_err(|why| why.to_string())
    }
}

/// Both, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards: whole instructions first, the last of
/// them with the displacement, and no branch back into them.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    use iced_x86::{Decoder, DecoderOptions, FlowControl};
    crate::more_guards::same(&KNOWN, code);
    for (at, len, _) in KNOWN {
        let mut decoder = Decoder::with_ip(64, code(at, len), at as u64, DecoderOptions::NONE);
        let (mut ends, mut relative) = (Vec::new(), Vec::new());
        while decoder.can_decode() {
            let i = decoder.decode();
            let from = i.ip() as usize - at;
            if from < ENTRY {
                ends.push(i.next_ip() as usize - at);
                if i.is_ip_rel_memory_operand() {
                    relative.push(from + decoder.get_constant_offsets(&i).displacement_offset());
                }
            }
            if matches!(i.flow_control(), FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch) {
                let to = i.near_branch_target() as usize;
                assert!(!(at..at + ENTRY).contains(&to), "{at:#x}: a branch to {to:#x}");
            }
        }
        assert_eq!((ends.last(), relative.as_slice()), (Some(&ENTRY), &RELATIVE[..]), "{at:#x}");
    }
}
