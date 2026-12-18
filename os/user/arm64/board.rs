//! EL0 endpoint for the board ABI. SVC immediates must be compile-time constants.
#[allow(dead_code)]
#[path = "../../arch/arm64/board_call.rs"]
mod contract;
pub(super) use contract::BoardCall;

macro_rules! board_call {
    ($op:ident) => {{
        let words: [u32; 8];
        let (a, b, c, d, e, f, g, h);
        // No register arguments. Only the reply prefix for this call is meaningful.
        unsafe {
            core::arch::asm!("svc #{id}", id = const $crate::board::BoardCall::$op as u16,
                out("x0") a, out("x1") b, out("x2") c, out("x3") d,
                out("x4") e, out("x5") f, out("x6") g, out("x7") h, options(nostack));
        }
        words = [a, b, c, d, e, f, g, h];
        words
    }};
}
