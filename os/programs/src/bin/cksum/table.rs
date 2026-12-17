pub const TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = (index as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            let polynomial = if crc & 0x8000_0000 != 0 { 0x04c1_1db7 } else { 0 };
            crc = (crc << 1) ^ polynomial;
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}
