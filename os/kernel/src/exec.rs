//! Static DCPU32-ELF1 loading and userspace process entry layout (ABI §§5–6).
//! The destination is private until the caller commits a successful load.
use dcpu32_os_abi::{elf::{Header, Segment, PROGRAM_HEADER_BYTES}, exec_argument_bytes, vm, ARG_MAX, EXEC_ARG_HEADER_BYTES, EXEC_ARG_MAX};
use crate::scheduler::LaunchArguments;

#[cfg(test)]
pub(super) use dcpu32_os_abi::elf::ENOEXEC;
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
    let header = Header::read(length, &mut read)?;
    let pc = header.entry;
    let mut launch = [0u8; START_HEADER_BYTES + ARG_MAX];
    let (launch_size, argument_bytes) = start_block(args, &mut launch)?;
    let launch_end = STACK_TOP + (launch_size as u32).next_multiple_of(PAGE);
    let mut previous_va = 0;
    let mut previous_end: u32 = 0;
    let mut previous_flags = 0;
    let mut entry_found = false;
    let mut image = dcpu32_os_abi::process::ImageBounds::EMPTY;
    let mut hash = dcpu32_os_abi::profile::ImageHash::new();
    let mut program_header = [0; PROGRAM_HEADER_BYTES];
    for position in header.table.step_by(PROGRAM_HEADER_BYTES) {
        read(position, &mut program_header)?;
        let Some(segment) = Segment::decode(&program_header)? else { continue; };
        segment.file_alignment()?;
        let Segment { offset, address: va, file_size, memory_size: size, flags, .. } = segment;
        if va < previous_va
            || flags & !7 != 0
            || (flags & 2 != 0 && flags != 6)
            || file_size > size
        {
            return Err(EINVAL);
        }
        previous_va = va;
        segment.file_end(length)?;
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
        image.include(va, va + file_size, flags & 1 != 0);
        previous_end = end;
        previous_flags = flags;
        if flags & 1 != 0 && pc >= va && file_size >= 4 && pc <= va + file_size - 4 {
            entry_found = true;
        }
        let pte_flags = 0x11 | ((flags & 4) >> 1) | ((flags & 2) << 1) | ((flags & 1) << 3);
        if flags & 1 != 0 { hash.segment(va, file_size); }
        dest.region(va, size, file_size, pte_flags, |position, bytes| {
            read(offset + position, bytes)?;
            if flags & 1 != 0 { hash.update(bytes); }
            Ok(())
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
    let string_bytes = args.len() - EXEC_ARG_HEADER_BYTES;
    let text = STACK_TOP + (launch_size - string_bytes) as u32;
    arguments.range = [text, argument_bytes as u32];
    arguments.env_bytes = (string_bytes - argument_bytes) as u32;
    arguments.stack_start = STACK_TOP;
    arguments.image = image;
    arguments.image_hash = hash.finish();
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
