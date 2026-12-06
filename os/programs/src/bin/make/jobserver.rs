use alloc::{format, vec::Vec};

use dcpu32_programs::io::write_all;
use dcpu32_user::{close, fcntl, fstat, pipe2, read, spawn::FileActions, stat::{S_IFIFO, S_IFMT}, EAGAIN, EINTR, F_DUPFD, F_GETFL, O_ACCMODE, O_NONBLOCK, O_RDONLY, O_WRONLY};

pub(super) const VARIABLE: &[u8] = b"DCPU32_MAKE_JOBSERVER";
const MAX_TOKENS: usize = 16;

pub(super) struct JobServer {
    read: i32,
    write: i32,
    jobs: usize,
}

impl JobServer {
    pub fn from_environment(value: &[u8], jobs: usize) -> Option<Self> {
        let mut fields = core::str::from_utf8(value).ok()?.split(',');
        let read = fields.next()?.parse().ok()?;
        let write = fields.next()?.parse().ok()?;
        let advertised = fields.next()?.parse::<usize>().ok()?;
        if advertised != jobs || jobs < 2 || fields.next().is_some() || read < 3 || write < 3 {
            return None;
        }
        let pipe_flags = |fd| Some(fcntl(fd, F_GETFL, 0).ok()? as u32 & (O_ACCMODE | O_NONBLOCK));
        if pipe_flags(read)? != O_RDONLY | O_NONBLOCK || pipe_flags(write)? != O_WRONLY | O_NONBLOCK {
            return None;
        }
        let input = fstat(read).ok()?;
        let output = fstat(write).ok()?;
        if input.st_mode & S_IFMT != S_IFIFO
            || output.st_mode & S_IFMT != S_IFIFO
            || (input.st_dev, input.st_ino) != (output.st_dev, output.st_ino)
        {
            return None;
        }
        Some(Self { read, write, jobs })
    }

    pub fn create(jobs: usize) -> Result<Option<Self>, u32> {
        if jobs < 2 {
            return Ok(None);
        }
        let (read, write) = pipe2(O_NONBLOCK)?;
        let mut server = Self { read, write, jobs };
        // Closed standard descriptors must stay closed in the recipe shell.
        for endpoint in [&mut server.read, &mut server.write] {
            if *endpoint < 3 {
                let raised = fcntl(*endpoint, F_DUPFD, 3)?;
                let _ = close(*endpoint);
                *endpoint = raised;
            }
        }
        write_all(server.write, &[b'T'; MAX_TOKENS][..(jobs - 1).min(MAX_TOKENS)])?;
        Ok(Some(server))
    }

    pub fn environment(&self) -> Vec<u8> {
        format!("DCPU32_MAKE_JOBSERVER={},{},{}", self.read, self.write, self.jobs).into_bytes()
    }

    pub fn close_in_child(&self, actions: &mut FileActions) -> Result<(), u32> {
        actions.add_close(self.read)?;
        actions.add_close(self.write)
    }

    pub fn take(&self) -> Result<bool, ()> {
        loop {
            match read(self.read, &mut [0]) {
                Ok(1) => return Ok(true),
                Err(EAGAIN) => return Ok(false),
                Err(EINTR) => (),
                _ => return Err(()),
            }
        }
    }

    pub fn release(&self) -> Result<(), ()> {
        loop {
            match write_all(self.write, b"T") {
                Ok(()) => return Ok(()),
                Err(EINTR) => (),
                Err(_) => return Err(()),
            }
        }
    }
}

impl Drop for JobServer {
    fn drop(&mut self) {
        let _ = close(self.read);
        let _ = close(self.write);
    }
}
