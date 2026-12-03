//! RFC 1952 framing over miniz_oxide's streaming raw DEFLATE codec.
use alloc::boxed::Box;
use dcpu32_user::EINVAL;
use miniz_oxide::{
    DataFormat, MZFlush, MZStatus,
    deflate::{core::CompressorOxide, stream::deflate},
    inflate::stream::{InflateState, inflate},
};
use super::stream::{Input, Output};

pub(super) const MAGIC: [u8; 2] = [0x1f, 0x8b];

pub(super) fn compress(input: &mut Input, output: &mut Output, level: u8) -> Result<(), u32> {
    output.bytes(&[MAGIC[0], MAGIC[1], 8, 0, 0, 0, 0, 0, 0, 3])?;
    let mut compressor = Box::<CompressorOxide>::default();
    compressor.set_format_and_level(DataFormat::Raw, level);
    let mut buffer = [0; 8192];
    let mut crc = Crc::new();
    loop {
        let data = input.available()?;
        let flush = if data.is_empty() { MZFlush::Finish } else { MZFlush::None };
        let result = deflate(&mut compressor, data, &mut buffer, flush);
        let status = result.status.map_err(|_| EINVAL)?;
        crc.update(&data[..result.bytes_consumed]);
        input.consume(result.bytes_consumed);
        output.bytes(&buffer[..result.bytes_written])?;
        if status == MZStatus::StreamEnd { break; }
        if result.bytes_consumed == 0 && result.bytes_written == 0 { return Err(EINVAL); }
    }
    output.bytes(&crc.finish().to_le_bytes())?;
    output.bytes(&(input.total as u32).to_le_bytes())
}

pub(super) fn decompress(input: &mut Input, output: &mut Output) -> Result<(), u32> {
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut buffer = [0; 8192];
    loop {
        header(input)?;
        state.reset(DataFormat::Raw);
        let mut crc = Crc::new();
        let start = output.total;
        loop {
            let data = input.available()?;
            let flush = if data.is_empty() { MZFlush::Finish } else { MZFlush::None };
            let result = inflate(&mut state, data, &mut buffer, flush);
            let status = result.status.map_err(|_| EINVAL)?;
            let chunk = &buffer[..result.bytes_written];
            input.consume(result.bytes_consumed);
            crc.update(chunk);
            output.bytes(chunk)?;
            if status == MZStatus::StreamEnd { break; }
            if result.bytes_consumed == 0 && result.bytes_written == 0 { return Err(EINVAL); }
        }
        let trailer = required::<8>(input)?;
        let recorded_crc = u32::from_le_bytes(trailer[..4].try_into().unwrap());
        let recorded_size = u32::from_le_bytes(trailer[4..].try_into().unwrap());
        if recorded_crc != crc.finish() || recorded_size != (output.total - start) as u32 {
            return Err(EINVAL);
        }
        // Concatenated gzip members and the trailing zero padding accepted by gzip.
        loop {
            match input.byte()? {
                None => return Ok(()),
                Some(0) => continue,
                Some(byte) if byte == MAGIC[0] && input.required()? == MAGIC[1] => break,
                _ => return Err(EINVAL),
            }
        }
    }
}

fn header(input: &mut Input) -> Result<(), u32> {
    let mut crc = Crc::new();
    crc.update(&MAGIC);
    let fields = required::<8>(input)?;
    crc.update(&fields);
    let flags = fields[1];
    if fields[0] != 8 || flags & 0xe0 != 0 { return Err(EINVAL); }
    if flags & 4 != 0 {
        let size = required::<2>(input)?;
        crc.update(&size);
        let mut remaining = usize::from(u16::from_le_bytes(size));
        while remaining != 0 {
            let data = input.available()?;
            let count = remaining.min(data.len());
            if count == 0 { return Err(EINVAL); }
            crc.update(&data[..count]);
            input.consume(count);
            remaining -= count;
        }
    }
    for flag in [8, 16] {
        if flags & flag == 0 { continue; }
        loop {
            let data = input.available()?;
            if data.is_empty() { return Err(EINVAL); }
            let end = data.iter().position(|&byte| byte == 0);
            let count = end.map_or(data.len(), |index| index + 1);
            crc.update(&data[..count]);
            input.consume(count);
            if end.is_some() { break; }
        }
    }
    if flags & 2 != 0 && u16::from_le_bytes(required::<2>(input)?) != crc.finish() as u16 {
        return Err(EINVAL);
    }
    Ok(())
}

fn required<const N: usize>(input: &mut Input) -> Result<[u8; N], u32> {
    let mut bytes = [0; N];
    for byte in &mut bytes { *byte = input.required()?; }
    Ok(bytes)
}

struct Crc(u32);

impl Crc {
    fn new() -> Self { Self(!0) }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            let index = (self.0 as u8 ^ byte) as usize;
            self.0 = CRC_TABLE[index] ^ (self.0 >> 8);
        }
    }

    fn finish(self) -> u32 { !self.0 }
}

const CRC_TABLE: [u32; 256] = {
    let mut entries = [0; 256];
    let mut index = 0;
    while index < entries.len() {
        let mut value = index as u32;
        let mut bits = 0;
        while bits < 8 {
            value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
            bits += 1;
        }
        entries[index] = value;
        index += 1;
    }
    entries
};
