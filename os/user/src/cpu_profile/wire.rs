use dcpu32_os_abi::profile::Sample;

// Keep the overflow counter adjacent to the sample. Moving the fixed metadata
// before the unused stack suffix lets IPC transfer only the words actually read.
#[repr(C)]
pub(crate) struct ReadReply {
    pub lost: u32,
    pub sample: Sample,
}

impl ReadReply {
    pub const EMPTY: Self = Self { lost: 0, sample: Sample::EMPTY };
    pub(crate) fn bytes(&mut self) -> &mut [u8] {
        const _: () = assert!(core::mem::size_of::<ReadReply>() == 4 + core::mem::size_of::<Sample>());
        // Sample and the counter contain initialized u32/u8 values, without padding.
        unsafe { core::slice::from_raw_parts_mut((self as *mut Self).cast(), core::mem::size_of::<Self>()) }
    }
    fn stack_end(&self) -> Result<usize, u32> {
        if self.sample.stack_len as usize > self.sample.stack.len() { return Err(crate::EIO); }
        Ok(core::mem::offset_of!(Sample, stack) + self.sample.stack_len as usize * 4)
    }
    pub fn pack(&mut self) -> Result<usize, u32> {
        let stack_end = self.stack_end()?;
        let meta = core::mem::offset_of!(Sample, fp);
        let bytes = self.sample.as_bytes_mut();
        bytes.copy_within(meta.., stack_end);
        Ok(4 + stack_end + bytes.len() - meta)
    }
    pub(crate) fn unpack(&mut self, size: usize) -> Result<(), u32> {
        let stack_end = self.stack_end()?;
        let meta = core::mem::offset_of!(Sample, fp);
        let bytes = self.sample.as_bytes_mut();
        if size != 4 + stack_end + bytes.len() - meta { return Err(crate::EIO); }
        bytes.copy_within(stack_end..size - 4, meta);
        // Padding from the packed metadata is outside stack_len, but callers
        // should never observe that padding as part of their captured stack.
        bytes[stack_end..meta].fill(0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_os_abi::profile::STACK_WORDS;

    #[test]
    fn variable_stack_payload_preserves_metadata_and_bounds() {
        for words in [0, 1, 64, STACK_WORDS] {
            let mut out = ReadReply::EMPTY;
            out.lost = 17;
            out.sample.fp = 0xabcdef;
            out.sample.modules[3] = 123;
            out.sample.pid = 42;
            out.sample.stack_len = words as u32;
            for (i, slot) in out.sample.stack[..words].iter_mut().enumerate() { *slot = i as u32 + 77; }
            let size = out.pack().unwrap();
            assert_eq!(size, core::mem::size_of::<ReadReply>() - 4 * (STACK_WORDS - words));
            let mut input = ReadReply::EMPTY;
            input.bytes()[..size].copy_from_slice(&out.bytes()[..size]);
            assert_eq!(input.unpack(size - 1), Err(crate::EIO));
            input.unpack(size).unwrap();
            assert_eq!((input.lost, input.sample.fp, input.sample.pid, input.sample.modules[3]), (17, 0xabcdef, 42, 123));
            for (i, &word) in input.sample.stack[..words].iter().enumerate() { assert_eq!(word, i as u32 + 77); }
            assert!(input.sample.stack[words..].iter().all(|&word| word == 0));
        }
    }
}
