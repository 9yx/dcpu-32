//! Static DCPU32-ELF1 executable and process entry layout (ABI §5–6).
//! Validation borrows file data and does not mutate guest memory.
//!
//! ```
//! use dcpu32_elf::{Image, LoadOptions, LoadError};
//! # fn inspect(file: &[u8]) -> Result<(), LoadError> {
//! let layout = Image::parse(file)?.validate(&LoadOptions::new(0x8000_0000))?;
//! let start = layout.start_block(&["app"], &[])?;
//! assert_eq!(start.bytes[0..4], 1u32.to_le_bytes());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

use std::{fmt, ops::Range};

/// Base virtual address for a statically linked user program.
pub const PROGRAM_BASE: u32 = 0x0040_0000;

pub const PROFILE_FLAGS: u32 = 0x4443_0101;
pub const SHARED_PROFILE_FLAGS: u32 = 0x4443_0102;
const PAGE: u64 = 4096;
const END: u64 = 1 << 32;
const PF_R: u32 = 4;
const PF_W: u32 = 2;
const PF_X: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadError(&'static str);
impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for LoadError {}

fn word(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}
fn half(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(data[off..off + 2].try_into().unwrap())
}

fn file_region(bytes: &[u8], start: u32, size: u32) -> Option<&[u8]> {
    let start = start as usize;
    bytes.get(start..start.checked_add(size as usize)?)
}

#[derive(Debug)]
pub struct Image<'a> {
    file: &'a [u8],
    headers: &'a [u8],
    entry: u32,
}

#[derive(Debug)]
pub struct Segment<'a> {
    pub va: u32,
    /// File-backed prefix; the remaining bytes up to mem_len are zero.
    pub file: &'a [u8],
    pub mem_len: u32,
    /// Raw ELF PF_R, PF_W and PF_X bits.
    pub elf_flags: u32,
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// Serialize a static DCPU32-ELF1 image from segments in virtual address order.
pub fn executable(entry: u32, segments: &[Segment<'_>]) -> Result<Vec<u8>, String> {
    encode_image(entry, segments, PAGE as u32, None)
}

/// Serialize a shared image whose last loadable segment contains PT_DYNAMIC.
pub fn shared_object(
    segments: &[Segment<'_>], alignment: u32, dynamic_offset: u32, dynamic_size: u32,
) -> Result<Vec<u8>, String> {
    let last = segments.last().ok_or("shared image has no metadata segment")?;
    if !alignment.is_power_of_two() || alignment < PAGE as u32
        || dynamic_size == 0
        || dynamic_offset.checked_add(dynamic_size).is_none_or(|end| end as usize > last.file.len())
    {
        return Err("invalid dynamic segment".into());
    }
    encode_image(0, segments, alignment, Some((dynamic_offset, dynamic_size)))
}

fn encode_image(
    entry: u32, segments: &[Segment<'_>], alignment: u32, dynamic: Option<(u32, u32)>,
) -> Result<Vec<u8>, String> {
    let nheaders = segments.len() + usize::from(dynamic.is_some());
    let count = u16::try_from(nheaders).map_err(|_| "too many segments")?;
    let mut out = vec![0; 52 + nheaders * 32];
    out[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    let (kind, flags) = if dynamic.is_some() { (3u16, SHARED_PROFILE_FLAGS) } else { (2, PROFILE_FLAGS) };
    out[16..18].copy_from_slice(&kind.to_le_bytes());
    put32(&mut out, 20, 1);
    put32(&mut out, 24, entry);
    put32(&mut out, 28, 52);
    put32(&mut out, 36, flags);
    out[40..42].copy_from_slice(&52u16.to_le_bytes());
    out[42..44].copy_from_slice(&32u16.to_le_bytes());
    out[44..46].copy_from_slice(&count.to_le_bytes());
    for (index, seg) in segments.iter().enumerate() {
        let offset = out.len() + ((seg.va as usize).wrapping_sub(out.len()) & (alignment as usize - 1));
        out.resize(offset, 0);
        let fields = [
            1,
            u32::try_from(offset).map_err(|_| "ELF exceeds 4 GiB")?,
            seg.va,
            0, // The process loader assigns physical frames.
            u32::try_from(seg.file.len()).map_err(|_| "segment too large")?,
            seg.mem_len,
            seg.elf_flags,
            alignment,
        ];
        let start = 52 + 32 * index;
        for (i, field) in fields.into_iter().enumerate() {
            put32(&mut out, start + 4 * i, field);
        }
        if let Some((relative, size)) = dynamic.filter(|_| index + 1 == segments.len()) {
            let file = fields[1].checked_add(relative).ok_or("dynamic file offset overflow")?;
            let address = seg.va.checked_add(relative).ok_or("dynamic address overflow")?;
            let start = 52 + 32 * segments.len();
            for (i, field) in [2, file, address, 0, size, size, seg.elf_flags, 4].into_iter().enumerate() {
                put32(&mut out, start + 4 * i, field);
            }
        }
        out.extend_from_slice(seg.file);
    }
    Ok(out)
}

impl Segment<'_> {
    /// R/W/X in ISA page table positions (bits 1, 2, 3).
    pub fn page_flags(&self) -> u8 {
        let f = self.elf_flags as u8;
        ((f & 4) >> 1) | ((f & 2) << 1) | ((f & 1) << 3)
    }

    fn range(&self) -> Range<u64> {
        let start = u64::from(self.va);
        start..start + u64::from(self.mem_len)
    }
}

impl<'a> Image<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, LoadError> {
        Self::parse_static(file, 0, PROFILE_FLAGS)
    }

    /// Read ELF32 segment headers for a specified machine and flag word.
    /// The loader always calls `parse` with the native DCPU profile.
    pub fn parse_static(file: &'a [u8], machine: u16, flags: u32) -> Result<Self, LoadError> {
        let h = file.get(..52).ok_or(LoadError("truncated ELF32 header"))?;
        if &h[..9] != b"\x7fELF\x01\x01\x01\x00\x00"
            || half(h, 16) != 2
            || half(h, 18) != machine
            || word(h, 20) != 1
            || word(h, 36) != flags
        {
            return Err(LoadError(if (machine, flags) == (0, PROFILE_FLAGS) {
                "expected a DCPU32-ELF1 executable"
            } else {
                "unexpected ELF32 executable type, machine or flags"
            }));
        }
        let count = half(h, 44);
        if half(h, 40) != 52 || half(h, 42) != 32 || !(1..u16::MAX).contains(&count) {
            return Err(LoadError(
                "invalid ELF header or program header table dimensions",
            ));
        }
        let headers = file_region(file, word(h, 28), u32::from(count) * 32)
            .ok_or(LoadError("program header table exceeds file"))?;
        Ok(Self {
            file,
            headers,
            entry: word(h, 24),
        })
    }

    pub fn validate(&self, options: &LoadOptions) -> Result<Layout<'a>, LoadError> {
        let sp = options.stack_top;
        let bottom = sp
            .checked_sub(options.stack_size)
            .ok_or(LoadError("stack underflow"))?;
        if sp % 16 != 0 || bottom == sp {
            return Err(LoadError("invalid user stack"));
        }
        let stack = u64::from(bottom)..u64::from(sp);
        let reserved = options.reserved_pages()?;
        if touches_reserved(&stack, &reserved) {
            return Err(LoadError("stack touches reserved page"));
        }
        let entry = u64::from(self.entry);
        if entry % 4 != 0 {
            return Err(LoadError("unaligned entry point"));
        }
        let mut executable_entry = false;
        let mut segments = Vec::new();
        let mut previous_va = None;
        let mut last_region = None;
        for ph in self.headers.chunks_exact(32) {
            match word(ph, 0) {
                0 => continue,
                1 => (),
                _ => return Err(LoadError("unsupported program header type")),
            }
            let (offset, va, file_size, mem_len, flags, align) = (
                word(ph, 4),
                word(ph, 8),
                word(ph, 16),
                word(ph, 20),
                word(ph, 24),
                word(ph, 28),
            );
            if previous_va.is_some_and(|last| va < last) {
                return Err(LoadError("unsorted PT_LOAD entries"));
            }
            previous_va = Some(va);
            if align > 1 && !align.is_power_of_two() {
                return Err(LoadError("invalid segment alignment"));
            }
            if va % align.max(PAGE as u32) != offset % align.max(PAGE as u32) {
                return Err(LoadError("incongruent PT_LOAD offset and address"));
            }
            if flags & !7 != 0 || (flags & PF_W != 0 && flags != PF_R | PF_W) {
                return Err(LoadError("invalid segment permissions"));
            }
            if file_size > mem_len {
                return Err(LoadError("segment file size exceeds its memory size"));
            }
            let file = file_region(self.file, offset, file_size)
                .ok_or(LoadError("segment exceeds file"))?;
            let seg = Segment {
                va,
                file,
                mem_len,
                elf_flags: flags,
            };
            let range = seg.range();
            if range.end > END {
                return Err(LoadError("segment exceeds address space"));
            }
            if !range.is_empty() {
                if let Some((previous, rights)) = &last_region {
                    check_regions(previous, *rights, &range, flags)?;
                }
                check_regions(&stack, PF_R | PF_W, &range, flags)?;
                if touches_reserved(&range, &reserved) {
                    return Err(LoadError("segment touches reserved page"));
                }
                if flags & PF_X != 0
                    && range.start <= entry
                    && entry + 4 <= range.start + u64::from(file_size)
                {
                    executable_entry = true;
                }
                last_region = Some((range, flags));
            }
            segments.push(seg);
        }
        if !executable_entry {
            return Err(LoadError(
                "entry instruction is outside file-backed executable code",
            ));
        }
        Ok(Layout {
            entry: self.entry,
            segments,
            stack,
            reserved,
        })
    }
}

fn pages(range: &Range<u64>) -> Range<u64> {
    range.start / PAGE..range.end.div_ceil(PAGE)
}
fn overlaps(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}
// Both regions are nonempty.
fn check_regions(
    a: &Range<u64>,
    a_flags: u32,
    b: &Range<u64>,
    b_flags: u32,
) -> Result<(), LoadError> {
    if overlaps(a, b) {
        return Err(LoadError("overlapping virtual memory ranges"));
    }
    if a_flags != b_flags && overlaps(&pages(a), &pages(b)) {
        return Err(LoadError("incompatible permissions on shared page"));
    }
    Ok(())
}

fn touches_reserved(range: &Range<u64>, reserved: &[Range<u64>]) -> bool {
    let p = pages(range);
    let first = reserved.partition_point(|r| r.end <= p.start);
    reserved.get(first).is_some_and(|r| r.start < p.end)
}

/// Environment-owned virtual ranges are unavailable at hardware page granularity.
pub struct LoadOptions {
    pub stack_top: u32,
    pub stack_size: u32,
    pub reserved: Vec<Range<u64>>,
}
impl LoadOptions {
    /// Use a 64 KiB descending stack, with launch data immediately above SP.
    pub fn new(stack_top: u32) -> Self {
        Self {
            stack_top,
            stack_size: 65536,
            reserved: Vec::new(),
        }
    }
    fn reserved_pages(&self) -> Result<Vec<Range<u64>>, LoadError> {
        let mut sorted = Vec::new();
        for range in &self.reserved {
            if range.start > range.end || range.end > END {
                return Err(LoadError("invalid reserved address range"));
            }
            if !range.is_empty() {
                sorted.push(pages(range));
            }
        }
        sorted.sort_unstable_by_key(|r| r.start);
        let mut merged: Vec<Range<u64>> = Vec::new();
        for r in sorted {
            if let Some(last) = merged.last_mut().filter(|last| last.end >= r.start) {
                last.end = last.end.max(r.end);
            } else {
                merged.push(r);
            }
        }
        Ok(merged)
    }
}

#[derive(Debug)]
pub struct Layout<'a> {
    entry: u32,
    segments: Vec<Segment<'a>>,
    stack: Range<u64>,
    reserved: Vec<Range<u64>>,
}

impl<'a> Layout<'a> {
    pub fn entry(&self) -> u32 {
        self.entry
    }
    pub fn segments(&self) -> &[Segment<'a>] {
        &self.segments
    }
    pub fn stack_top(&self) -> u32 {
        self.stack.end as u32
    }
    pub fn stack_bottom(&self) -> u32 {
        self.stack.start as u32
    }

    /// Builds the four entry words, both naturally aligned vectors and their
    /// NUL-terminated byte strings. An array terminator is present even when empty.
    pub fn start_block<T: AsRef<[u8]>>(
        &self,
        argv: &[T],
        envp: &[T],
    ) -> Result<StartBlock, LoadError> {
        let base = self.stack.end;
        let overflow = LoadError("launch data exceeds address space");
        let argc = i32::try_from(argv.len()).map_err(|_| LoadError("argc exceeds INT_MAX"))?;
        let argv_addr = base + 16;
        let envp_addr = argv_addr + (u64::from(argc as u32) + 1) * 4;
        let env_slots = (envp.len() as u64)
            .checked_add(1)
            .and_then(|n| n.checked_mul(4))
            .ok_or(overflow)?;
        let string_addr = envp_addr.checked_add(env_slots).ok_or(overflow)?;
        let mut end = string_addr;
        for string in argv.iter().chain(envp) {
            let s = string.as_ref();
            if s.contains(&0) {
                return Err(LoadError("embedded NUL in process argument or environment"));
            }
            end = end
                .checked_add(s.len() as u64)
                .and_then(|n| n.checked_add(1))
                .ok_or(overflow)?;
        }
        if end > END {
            return Err(overflow);
        }
        let launch = base..end;
        if touches_reserved(&launch, &self.reserved) {
            return Err(LoadError("launch data touches reserved page"));
        }
        for segment in self.segments.iter().filter(|seg| seg.mem_len != 0) {
            check_regions(&launch, PF_R | PF_W, &segment.range(), segment.elf_flags)?;
        }
        let len = usize::try_from(end - base).map_err(|_| overflow)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| LoadError("cannot allocate launch data"))?;
        for w in [1, argc as u32, argv_addr as u32, envp_addr as u32] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let mut ptr = string_addr;
        for group in [argv, envp] {
            for value in group {
                bytes.extend_from_slice(&(ptr as u32).to_le_bytes());
                ptr += value.as_ref().len() as u64 + 1;
            }
            bytes.extend_from_slice(&[0; 4]);
        }
        for value in argv.iter().chain(envp) {
            bytes.extend_from_slice(value.as_ref());
            bytes.push(0);
        }
        Ok(StartBlock {
            sp: self.stack_top(),
            block_va: base as u32,
            bytes,
        })
    }
}

#[derive(Debug)]
pub struct StartBlock {
    pub sp: u32,
    /// Address of the first byte in `bytes`; pass in register A.
    pub block_va: u32,
    pub bytes: Vec<u8>,
}
