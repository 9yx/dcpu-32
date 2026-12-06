extern crate alloc;

use alloc::vec::Vec;
use core::{cell::{Cell, RefCell}, ffi::CStr, ptr};

/// Native error-information header. Both offsets are relative to the header.
/// The message table contains 16-bit offsets to null-terminated strings. The
/// binary-data field points to a byte count followed by that many bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct ErrorInfo {
    pub fixed_bytes: u32,
    pub error: u32,
    pub detail_count: u32,
    pub message_offsets: u32,
    pub binary_data: u32,
}

#[derive(Clone, Copy)]
struct Diagnostic {
    error: u32,
    messages: &'static [&'static CStr],
}

#[derive(Default)]
pub(super) struct ErrorDetails {
    diagnostic: Cell<Option<Diagnostic>>,
    blocks: RefCell<Vec<Vec<u32>>>,
}

impl ErrorDetails {
    pub(super) fn record(&self, error: u32, messages: &'static [&'static CStr]) {
        self.diagnostic.set(Some(Diagnostic { error, messages }));
    }

    pub(super) fn get(&self) -> *mut ErrorInfo {
        let Some(diagnostic) = self.diagnostic.get() else { return ptr::null_mut(); };
        let mut blocks = self.blocks.borrow_mut();
        if blocks.try_reserve(1).is_err() { return ptr::null_mut(); }

        const WORD: usize = core::mem::size_of::<u32>();
        const FIXED_BYTES: usize = core::mem::size_of::<ErrorInfo>();
        const TABLE_WORD: usize = FIXED_BYTES / WORD + 1;
        let texts = diagnostic.messages.iter().map(|message| message.to_bytes_with_nul());
        let text_start = TABLE_WORD + texts.len().div_ceil(2);
        let words = text_start + texts.clone().map(|text| text.len().div_ceil(WORD)).sum::<usize>();
        if words > usize::from(u16::MAX) / WORD { return ptr::null_mut(); }

        let mut block = Vec::new();
        if block.try_reserve_exact(words).is_err() { return ptr::null_mut(); }
        block.extend_from_slice(&[
            FIXED_BYTES as u32, diagnostic.error, texts.len() as u32,
            (TABLE_WORD * WORD) as u32, FIXED_BYTES as u32, 0,
        ]);
        block.resize(text_start, 0);
        for (index, text) in texts.enumerate() {
            let offset = (block.len() * WORD) as u16;
            let table_word = &mut block[TABLE_WORD + index / 2];
            let slot = (index % 2) * 2;
            let mut offsets = table_word.to_ne_bytes();
            offsets[slot..slot + 2].copy_from_slice(&offset.to_ne_bytes());
            *table_word = u32::from_ne_bytes(offsets);
            for chunk in text.chunks(WORD) {
                let mut bytes = [0; WORD];
                bytes[..chunk.len()].copy_from_slice(chunk);
                block.push(u32::from_ne_bytes(bytes));
            }
        }
        let info = block.as_mut_ptr().cast();
        blocks.push(block);
        info
    }

    pub(super) fn free(&self, info: *const ErrorInfo) -> bool {
        let mut blocks = self.blocks.borrow_mut();
        let Some(index) = blocks.iter().position(|block| block.as_ptr().cast() == info) else {
            return false;
        };
        blocks.swap_remove(index);
        true
    }
}
