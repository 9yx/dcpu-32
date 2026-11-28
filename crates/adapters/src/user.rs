//! Development loader for a static user process and a guest supervisor trap handler.
//! Page tables and user memory occupy fresh physical frames disjoint from the handler.
use crate::board::Board;
use crate::elf::{self, Image, LoadOptions, Segment};
use dcpu32_application::boot::{self, Entry, Region};
use dcpu32_application::runtime::Machine;

pub const PROGRAM_BASE: u32 = 0x0040_0000;
const STACK_TOP: u32 = 0x8000_0000;

/// A linked single-segment RX image. The input must have been assembled at PROGRAM_BASE.
pub fn executable(code: &[u8]) -> Result<Vec<u8>, String> {
    let size = u32::try_from(code.len()).map_err(|_| "program too large")?;
    if size < 4 || PROGRAM_BASE.checked_add(size).is_none() {
        return Err("invalid program size".into());
    }
    elf::executable(
        PROGRAM_BASE,
        &[Segment {
            va: PROGRAM_BASE,
            file: code,
            mem_len: size,
            elf_flags: 5,
        }],
    )
}

/// Boot a static application in U, with the supervisor image installed at TVEC=0.
/// Failed setup drops the private board before exposing any machine to the caller.
pub fn load(
    ram: usize,
    handler: &[u8],
    elf: &[u8],
    argv: &[String],
    envp: &[String],
    cached: bool,
) -> Result<Machine<Board>, String> {
    if handler.len() < 4 {
        return Err("supervisor needs an instruction at TVEC=0".into());
    }
    let image = Image::parse(elf).map_err(|e| e.to_string())?;
    let layout = image
        .validate(&LoadOptions::new(STACK_TOP))
        .map_err(|e| e.to_string())?;
    let start = layout.start_block(argv, envp).map_err(|e| e.to_string())?;
    let board = Board::new(ram, handler)?;
    let entry = Entry {
        pc: layout.entry(),
        sp: start.sp,
        start_block: start.block_va,
    };
    let segments = layout.segments().iter().map(|seg| Region {
        address: seg.va,
        size: seg.mem_len,
        data: seg.file,
        rights: u32::from(seg.page_flags()),
    });
    let stack = Region {
        address: layout.stack_bottom(),
        size: layout.stack_top() - layout.stack_bottom(),
        data: &[],
        rights: 6,
    };
    let arguments = Region {
        address: start.block_va,
        size: u32::try_from(start.bytes.len()).map_err(|_| "launch block too large")?,
        data: &start.bytes,
        rights: 6,
    };
    boot::start(
        board,
        handler.len(),
        entry,
        segments.chain([stack, arguments]),
        cached,
    )
}
