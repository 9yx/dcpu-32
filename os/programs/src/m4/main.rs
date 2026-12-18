#![no_std]
#![no_main]
extern crate alloc;
use alloc::vec::Vec;
use dcpu32_programs::{
    io::{diagnostic, input, write_all},
    m4::{Host, Processor, Result, LIMIT},
    startup::Startup,
};
use dcpu32_user::{close, execvp_iter, exit, fork, read, temporary::mkstemp, waitpid, EINTR};

dcpu32_programs::entry!(run; allocator);

struct Guest<'a, 'b>(&'a Startup<'b>);

impl Host for Guest<'_, '_> {
    fn load(&mut self, path: &[u8]) -> Result<Vec<u8>> {
        input(path, |fd| {
            let mut data = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                match read(fd, &mut buffer) {
                    Ok(0) => return Ok(data),
                    Ok(n) if data.len() + n <= LIMIT => data.extend_from_slice(&buffer[..n]),
                    Ok(_) => return Err(dcpu32_user::EOVERFLOW),
                    Err(EINTR) => continue,
                    Err(e) => return Err(e),
                }
            }
        })
        .map_err(|_| b"cannot read input or input too large".as_slice())
    }
    fn write(&mut self, fd: i32, data: &[u8]) -> Result<()> {
        write_all(fd, data).map_err(|_| b"write failed".as_slice())
    }
    fn command(&mut self, command: &[u8]) -> Result<i32> {
        let child = fork().map_err(|_| b"cannot fork".as_slice())?;
        if child == 0 {
            let path = self.0.environment().find_map(|s| s.strip_prefix(b"PATH="));
            let _ = execvp_iter(
                b"sh",
                path,
                [b"sh".as_slice(), b"-c", command],
                self.0.environment(),
            );
            exit(127);
        }
        loop {
            match waitpid(child, 0) {
                Ok((_, s)) => {
                    return Ok(if s & 127 == 0 {
                        (s >> 8) & 255
                    } else {
                        128 + (s & 127)
                    })
                }
                Err(EINTR) => continue,
                Err(_) => return Err(b"waitpid failed"),
            }
        }
    }
    fn temporary(&mut self, template: &mut [u8]) -> Result<()> {
        mkstemp(template)
            .and_then(close)
            .map_err(|_| b"cannot create temporary file".as_slice())
    }
}

fn run(start: &Startup<'_>) -> i32 {
    match Processor::default().run(&mut Guest(start), start.operands()) {
        Ok(code) => code,
        Err(message) => {
            diagnostic(b"m4", b"", message);
            1
        }
    }
}
