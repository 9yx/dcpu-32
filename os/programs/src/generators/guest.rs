use alloc::{string::String, vec::Vec};
use dcpu32_programs::{
    generators::Result,
    io::{diagnostic, input, write_all},
};
use dcpu32_user::{close, open_mode, read, O_CREAT, O_NOFOLLOW, O_NONBLOCK, O_TRUNC, O_WRONLY};

pub fn source(path: &[u8]) -> Result<String> {
    input(path, |fd| {
        let mut bytes = Vec::new();
        let mut buf = [0; 1024];
        loop {
            let n = read(fd, &mut buf)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > 32768 {
                return Err(dcpu32_user::EOVERFLOW);
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        String::from_utf8(bytes).map_err(|_| dcpu32_user::EINVAL)
    })
    .map_err(|_| "cannot read specification")
}

pub fn save(path: &str, data: &str) -> Result<()> {
    let fd = open_mode(
        path.as_bytes(),
        O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW | O_NONBLOCK,
        0o666,
    )
    .map_err(|_| "cannot open output")?;
    let result = write_all(fd, data.as_bytes());
    result.and(close(fd)).map_err(|_| "cannot write output")
}

pub fn status(name: &[u8], result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => {
            diagnostic(name, b"", e.as_bytes());
            1
        }
    }
}
