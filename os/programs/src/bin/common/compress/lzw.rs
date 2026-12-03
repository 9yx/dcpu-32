//! UNIX .Z, with width-dependent groups and the block-mode CLEAR code.
use alloc::{vec, vec::Vec};
use dcpu32_user::EINVAL;
use super::stream::{Input, Output};

pub(super) const MAGIC: [u8; 2] = [0x1f, 0x9d];
const CLEAR: usize = 256;
const FIRST: usize = 257;
const INITIAL_WIDTH: usize = 9;
const INTERVAL: u64 = 10_000;

struct Writer {
    data: [u8; 16],
    codes: usize,
    width: usize,
}

impl Writer {
    fn new() -> Self {
        Self { data: [0; 16], codes: 0, width: INITIAL_WIDTH }
    }

    fn emit(&mut self, output: &mut Output, code: usize) -> Result<(), u32> {
        let start = self.codes * self.width;
        let offset = start / 8;
        let bits = ((code as u32) << (start % 8)).to_le_bytes();
        let length = (self.width + start % 8).div_ceil(8);
        for (byte, bits) in self.data[offset..offset + length].iter_mut().zip(bits) {
            *byte |= bits;
        }
        self.codes += 1;
        if self.codes == 8 { self.flush(output, true)?; }
        Ok(())
    }

    fn flush(&mut self, output: &mut Output, padded: bool) -> Result<(), u32> {
        if self.codes != 0 {
            let count = if padded { self.width } else { (self.codes * self.width).div_ceil(8) };
            output.bytes(&self.data[..count])?;
            self.codes = 0;
            self.data.fill(0);
        }
        Ok(())
    }
}

struct Dictionary {
    slots: Vec<u64>,
    shift: u32,
}

impl Dictionary {
    fn new(width: usize) -> Self {
        Self { slots: vec![0; 2 << width], shift: 31 - width as u32 }
    }

    fn find(&mut self, prefix: usize, byte: u8) -> (u32, &mut u64) {
        let key = ((prefix as u32) << 8) | u32::from(byte);
        let mut index = (key.wrapping_mul(0x9e37_79b9) >> self.shift) as usize;
        while self.slots[index] != 0 && (self.slots[index] >> 16) as u32 != key {
            index = (index + 1) & (self.slots.len() - 1);
        }
        (key, &mut self.slots[index])
    }
}

pub(super) fn compress(input: &mut Input, output: &mut Output, maximum: u8) -> Result<(), u32> {
    output.bytes(&[MAGIC[0], MAGIC[1], maximum | 0x80])?;
    let Some(first) = input.byte()? else { return Ok(()); };
    let maximum = usize::from(maximum);
    let limit = 1 << maximum;
    let mut dictionary = Dictionary::new(maximum);
    let mut next = FIRST;
    let mut writer = Writer::new();
    let mut prefix = usize::from(first);
    let mut checkpoint = INTERVAL;
    let mut best_ratio = 0;
    let mut read = 1u64;
    loop {
        let data = input.available()?;
        if data.is_empty() { break; }
        for &byte in data {
            read += 1;
            let (key, slot) = dictionary.find(prefix, byte);
            if *slot != 0 {
                prefix = (*slot & 0xffff) as usize;
                continue;
            }
            widen(&mut writer, output, next, maximum)?;
            writer.emit(output, prefix)?;
            prefix = usize::from(byte);
            let reset = if maximum == INITIAL_WIDTH && next + 1 == limit {
                // Older .Z readers try to widen a full nine-bit dictionary.
                // A legal CLEAR before the last insertion keeps them at nine bits.
                true
            } else if next < limit {
                *slot = (u64::from(key) << 16) | next as u64;
                next += 1;
                false
            } else if read >= checkpoint {
                checkpoint = read + INTERVAL;
                let ratio = read.saturating_mul(1024)
                    / (output.total + (writer.codes * writer.width).div_ceil(8) as u64);
                let fell = ratio < best_ratio;
                best_ratio = ratio;
                fell
            } else {
                false
            };
            if reset {
                writer.emit(output, CLEAR)?;
                writer.flush(output, true)?;
                writer.width = INITIAL_WIDTH;
                next = FIRST;
                best_ratio = 0;
                dictionary.slots.fill(0);
            }
        }
        let count = data.len();
        input.consume(count);
    }
    widen(&mut writer, output, next, maximum)?;
    writer.emit(output, prefix)?;
    writer.flush(output, false)
}

fn widen(writer: &mut Writer, output: &mut Output, next: usize, maximum: usize) -> Result<(), u32> {
    // At emission the compressor's dictionary is one entry ahead of the decoder.
    if writer.width < maximum && next > (1 << writer.width) {
        writer.flush(output, true)?;
        writer.width += 1;
    }
    Ok(())
}

struct Reader {
    data: [u8; 16],
    count: usize,
    next: usize,
    width: usize,
}

impl Reader {
    fn new() -> Self {
        Self { data: [0; 16], count: 0, next: 0, width: INITIAL_WIDTH }
    }

    fn code(&mut self, input: &mut Input) -> Result<Option<usize>, u32> {
        if self.next == self.count {
            self.data.fill(0);
            let mut size = 0;
            while size < self.width {
                let Some(byte) = input.byte()? else { break; };
                self.data[size] = byte;
                size += 1;
            }
            if size == 0 { return Ok(None); }
            self.next = 0;
            self.count = (size * 8) / self.width;
            if self.count == 0 { return Err(EINVAL); }
        }
        let start = self.next * self.width;
        let offset = start / 8;
        let mut bits = [0; 4];
        let count = 3.min(self.data.len() - offset);
        bits[..count].copy_from_slice(&self.data[offset..offset + count]);
        self.next += 1;
        Ok(Some(((u32::from_le_bytes(bits) >> (start % 8)) & ((1 << self.width) - 1)) as usize))
    }

    fn change(&mut self, width: usize) {
        // Any unread codes at this point are padding from the old-width group.
        self.next = self.count;
        self.width = width;
    }
}

pub(super) fn decompress(input: &mut Input, output: &mut Output) -> Result<(), u32> {
    let flags = input.required()?;
    let maximum = usize::from(flags & 0x1f);
    if !(9..=16).contains(&maximum) || flags & 0x60 != 0 { return Err(EINVAL); }
    let block_mode = flags & 0x80 != 0;
    let first = if block_mode { FIRST } else { CLEAR };
    let limit = 1 << maximum;
    let mut table = vec![(0u16, 0u8); limit];
    let mut next = first;
    let mut previous = None;
    let mut initial = 0;
    let mut reader = Reader::new();
    let mut reversed = Vec::new();
    loop {
        if reader.width < maximum && next == (1 << reader.width) {
            reader.change(reader.width + 1);
        }
        let Some(code) = reader.code(input)? else { return Ok(()); };
        if block_mode && code == CLEAR {
            if previous.is_none() { return Err(EINVAL); }
            reader.change(INITIAL_WIDTH);
            next = first;
            previous = None;
            continue;
        }
        reversed.clear();
        let mut entry = code;
        if code == next && next < limit {
            entry = previous.ok_or(EINVAL)?;
            reversed.push(initial);
        } else if code >= next {
            return Err(EINVAL);
        }
        if previous.is_none() && code >= 256 { return Err(EINVAL); }
        while entry >= 256 {
            if entry < first || entry >= next { return Err(EINVAL); }
            let (prefix, suffix) = table[entry];
            reversed.push(suffix);
            entry = usize::from(prefix);
        }
        initial = entry as u8;
        reversed.push(initial);
        reversed.reverse();
        output.bytes(&reversed)?;
        if let Some(previous) = previous {
            if next < limit {
                table[next] = (previous as u16, initial);
                next += 1;
            }
        }
        previous = Some(code);
    }
}
