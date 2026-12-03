//! Read-only MMIO assigned to the POSIX and Hercules device services.

const DATA: *const u32 = 0xffff_6000 as *const u32;
const VALID: u32 = 1 << 31;

pub(super) fn fill(output: &mut [u8]) -> Result<(), u32> {
    for chunk in output.chunks_mut(3) {
        let word = unsafe { DATA.read_volatile() };
        if word & VALID == 0 {
            return Err(dcpu32_user::ENOSYS);
        }
        chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
    }
    Ok(())
}
