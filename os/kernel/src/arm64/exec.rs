//! ARM64 EL0 image handoff. The POSIX service staged both buffers.
use super::{client_sp, scheduler};
#[path = "../../../arch/arm64/exec_layout.rs"]
pub(crate) mod layout;

pub(super) const TRAMPOLINE: u32 = 0x4050000c;
const HEADER: u32 = dcpu32_os_abi::EXEC_ARG_HEADER_BYTES as u32;

pub(super) unsafe fn prepare(owner: usize, req: scheduler::ExecRequest) -> Result<scheduler::ExecImage, u32> {
    if owner < 2
        || req.image != layout::EXEC as u32
        || req.image_len > layout::LIMIT as u32
        || req.args != layout::ARGS as u32
        || !(HEADER..=dcpu32_os_abi::EXEC_ARG_MAX as u32).contains(&req.args_len)
    {
        return Err(22);
    }
    let bytes =
        core::slice::from_raw_parts((req.args + HEADER) as *const u8, (req.args_len - HEADER) as usize);
    // The POSIX block also contains envp. Only publish argv in ps.
    let count = (req.args as *const u16).read_unaligned() as usize;
    let mut end = 0;
    for _ in 0..count {
        end += bytes[end..].iter().position(|&b| b == 0).ok_or(22u32)? + 1;
    }
    let bytes = &bytes[..end];
    let name = bytes.split(|&b| b == 0).next().unwrap_or_default();
    let mut command = [0; dcpu32_os_abi::process::NAME_BYTES];
    let n = name.len().min(command.len() - 1);
    command[..n].copy_from_slice(&name[..n]);
    Ok(scheduler::ExecImage {
        root: owner as u32,
        pc: TRAMPOLINE,
        sp: &raw const client_sp as u32,
        start_block: req.image_len,
        command,
        arguments: scheduler::LaunchArguments::capture(bytes),
    })
}
