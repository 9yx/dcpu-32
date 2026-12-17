#![no_std]
mod crc;

#[no_mangle]
pub extern "C" fn dcpu_crc_step(value: u32, byte: u8) -> u32 {
    crc::update(value, byte)
}
