#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    printf::next_operand_byte,
    startup::Startup,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    if print(start).is_err() {
        diagnostic(b"echo", b"", b"cannot write output");
        return 1;
    }
    0
}

fn print(start: &Startup<'_>) -> Result<(), u32> {
    let mut buffer = [0; 512];
    let mut used = 0;
    let mut emit = |byte| -> Result<(), u32> {
        buffer[used] = byte;
        used += 1;
        if used == buffer.len() {
            write_all(1, &buffer)?;
            used = 0;
        }
        Ok(())
    };
    for (index, mut arg) in start.operands().enumerate() {
        if index != 0 {
            emit(b' ')?;
        }
        while !arg.is_empty() {
            let Some(byte) = next_operand_byte(&mut arg) else {
                return write_all(1, &buffer[..used]);
            };
            emit(byte)?;
        }
    }
    emit(b'\n')?;
    write_all(1, &buffer[..used])
}
