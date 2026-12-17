#[cfg(not(target_arch = "aarch64"))]
#[path = "table.rs"]
mod table;

pub fn update(crc: u32, byte: u8) -> u32 {
    #[cfg(target_arch = "aarch64")]
    let table = {
        extern "C" {
            static dcpu_crc_table: [u32; 256];
        }
        // The signed provider exports an immutable table of 256 words.
        unsafe { &dcpu_crc_table }
    };
    #[cfg(not(target_arch = "aarch64"))]
    let table = &table::TABLE;
    (crc << 8) ^ table[((crc >> 24) as u8 ^ byte) as usize]
}
