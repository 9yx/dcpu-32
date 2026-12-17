#![no_std]
mod table;

#[no_mangle]
pub static dcpu_crc_table: [u32; 256] = table::TABLE;
