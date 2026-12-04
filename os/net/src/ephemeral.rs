//! Search the dynamic port range from an entropy-selected starting port.

use dcpu32_user::EADDRINUSE;

pub(crate) const FIRST_PORT: u16 = 49152;

pub(crate) fn find_port(entropy: u16, mut busy: impl FnMut(u16) -> bool) -> Result<u16, u32> {
    let start = FIRST_PORT | entropy;
    (start..=u16::MAX).chain(FIRST_PORT..start)
        .find(|port| !busy(*port)).ok_or(EADDRINUSE)
}
