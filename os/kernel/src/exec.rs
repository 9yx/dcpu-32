//! Static DCPU32-ELF1 loading and userspace process entry layout (ABI §§5–6).
//! The destination is private until the caller commits a successful load.
use dcpu32_os_abi::{exec_argument_bytes, vm, ARG_MAX, EXEC_ARG_HEADER_BYTES, EXEC_ARG_MAX};
use crate::scheduler::LaunchArguments;

pub(super) const ENOEXEC: u32 = 8;
pub(super) const E2BIG: u32 = 7;
const EINVAL: u32 = 22;
const PAGE: u32 = vm::PAGE_SIZE;
pub(super) const STACK_TOP: u32 = 0x8000_0000;
const STACK_SIZE: u32 = 65536;
const MMIO: u32 = 0xffff_0000;
const START_HEADER_BYTES: usize = 16;

// The adapter allocates fresh zeroed pages and preserves existing contents
// when adjacent segments with equal permissions occupy the same page.
pub(super) trait AddressSpace {
    fn region(
        &mut self,
        va: u32,
        size: u32,
        initialized: u32,
        pte_flags: u32,
        read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<(), u32>;
}

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

// Caller supplies space for the largest pointer table and accepted blob.
// Both pointer vectors have a trailing zero, including for the empty list.
fn start_block(args: &[u8], output: &mut [u8]) -> Result<(usize, usize), u32> {
    if args.len() < EXEC_ARG_HEADER_BYTES {
        return Err(EINVAL);
    }
    let argc = half(args, 0) as usize;
    let envc = half(args, 2) as usize;
    let strings = &args[EXEC_ARG_HEADER_BYTES..];
    if args.len() > EXEC_ARG_MAX || exec_argument_bytes(strings.len(), argc + envc) > ARG_MAX {
        return Err(E2BIG);
    }
    let argv = START_HEADER_BYTES;
    let envp = argv + (argc + 1) * 4;
    let text = envp + (envc + 1) * 4;
    put(output, 0, 1);
    put(output, 4, argc as u32);
    put(output, 8, STACK_TOP + argv as u32);
    put(output, 12, STACK_TOP + envp as u32);
    let mut used = 0;
    let mut argument_bytes = 0;
    for (group, count) in [(argv, argc), (envp, envc)] {
        for i in 0..count {
            let n = strings[used..]
                .iter()
                .position(|&byte| byte == 0)
                .ok_or(EINVAL)?;
            put(output, group + i * 4, STACK_TOP + (text + used) as u32);
            used += n + 1;
        }
        put(output, group + count * 4, 0);
        if group == argv {
            argument_bytes = used;
        }
    }
    if used != strings.len() {
        return Err(EINVAL);
    }
    output[text..text + used].copy_from_slice(strings);
    Ok((text + used, argument_bytes))
}

pub(super) fn load(
    length: u32,
    mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    args: &[u8],
    dest: &mut impl AddressSpace,
) -> Result<(u32, LaunchArguments), u32> {
    let mut header = [0; 52];
    let bytes = header.len().min(length as usize);
    read(0, &mut header[..bytes])?;
    // Keep ELF files out of the command-interpreter fallback in execvp.
    if !header[..bytes].starts_with(b"\x7fELF") {
        return Err(ENOEXEC);
    }
    if bytes != header.len() {
        return Err(EINVAL);
    }
    let h = &header;
    if &h[..9] != b"\x7fELF\x01\x01\x01\x00\x00"
        || half(h, 16) != 2
        || half(h, 18) != 0
        || word(h, 20) != 1
        || word(h, 36) != 0x4443_0101
        || half(h, 40) != 52
        || half(h, 42) != 32
    {
        return Err(EINVAL);
    }
    let count = half(h, 44);
    let pc = word(h, 24);
    if count == 0 || count == u16::MAX || pc & 3 != 0 {
        return Err(EINVAL);
    }
    let start = word(h, 28);
    let end = start.checked_add(u32::from(count) * 32).ok_or(EINVAL)?;
    if end > length {
        return Err(EINVAL);
    }
    let mut launch = [0u8; START_HEADER_BYTES + ARG_MAX];
    let (launch_size, argument_bytes) = start_block(args, &mut launch)?;
    let launch_end = STACK_TOP + (launch_size as u32).next_multiple_of(PAGE);
    let mut previous_va = 0;
    let mut previous_end: u32 = 0;
    let mut previous_flags = 0;
    let mut entry_found = false;
    let mut program_header = [0; 32];
    for index in 0..u32::from(count) {
        read(start + index * 32, &mut program_header)?;
        let header = &program_header;
        match word(header, 0) {
            0 => continue, // PT_NULL
            1 => (),
            _ => return Err(EINVAL),
        }
        let offset = word(header, 4);
        let va = word(header, 8);
        let file_size = word(header, 16);
        let size = word(header, 20);
        let flags = word(header, 24);
        let align = word(header, 28);
        if va < previous_va
            || (align > 1 && !align.is_power_of_two())
            || (va ^ offset) & (align.max(PAGE) - 1) != 0
            || flags & !7 != 0
            || (flags & 2 != 0 && flags != 6)
            || file_size > size
        {
            return Err(EINVAL);
        }
        previous_va = va;
        let file_end = offset.checked_add(file_size).ok_or(EINVAL)?;
        if file_end > length {
            return Err(EINVAL);
        }
        if size == 0 {
            continue;
        }
        let end = va.checked_add(size).ok_or(EINVAL)?;
        if va < PAGE
            || end > MMIO
            || (va < vm::END && end > vm::START)
            || (va < launch_end && end > STACK_TOP - STACK_SIZE)
            || va < previous_end
            || (flags != previous_flags && va < previous_end.next_multiple_of(PAGE))
        {
            return Err(EINVAL);
        }
        previous_end = end;
        previous_flags = flags;
        if flags & 1 != 0 && pc >= va && file_size >= 4 && pc <= va + file_size - 4 {
            entry_found = true;
        }
        let pte_flags = 0x11 | ((flags & 4) >> 1) | ((flags & 2) << 1) | ((flags & 1) << 3);
        dest.region(va, size, file_size, pte_flags, |position, bytes| {
            read(offset + position, bytes)
        })?;
    }
    if !entry_found {
        return Err(EINVAL);
    }
    dest.region(STACK_TOP - STACK_SIZE, STACK_SIZE, 0, 0x17, |_, _| Ok(()))?;
    dest.region(STACK_TOP, launch_size as u32, launch_size as u32, 0x17, |offset, bytes| {
        let offset = offset as usize;
        bytes.copy_from_slice(&launch[offset..offset + bytes.len()]);
        Ok(())
    })?;
    let argv = &args[EXEC_ARG_HEADER_BYTES..EXEC_ARG_HEADER_BYTES + argument_bytes];
    let mut arguments = LaunchArguments::capture(argv);
    if !argv.is_empty() {
        arguments.range = [word(&launch, START_HEADER_BYTES), argument_bytes as u32];
    }
    Ok((pc, arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_vectors_reject_truncation_extra_bytes_and_excessive_counts() {
        let mut storage = [0u8; START_HEADER_BYTES + ARG_MAX];
        for bad in [
            &b"\x00"[..],
            b"\x01\x00\x00\x00arg",
            b"\x00\x00\x00\x00trailing\x00",
        ] {
            assert_eq!(start_block(bad, &mut storage), Err(EINVAL));
        }
        assert_eq!(start_block(b"\x00\x00\xff\xff", &mut storage), Err(E2BIG));
        assert_eq!(start_block(&[0; 4], &mut storage), Ok((24, 0)));
        assert_eq!(&storage[16..24], &[0; 8]);
    }
}
