use alloc::vec::Vec;
use dcpu32_programs::io::write_all;
use dcpu32_user::{EINTR, EIO, close, read};

pub(super) struct Fd(pub i32);

impl Drop for Fd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            let _ = close(self.0);
        }
    }
}

impl Fd {
    pub fn close(mut self) -> Result<(), u32> {
        let fd = core::mem::replace(&mut self.0, -1);
        close(fd)
    }
}

pub(super) fn read_some(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    loop {
        match read(fd, bytes) {
            Err(EINTR) => {}
            result => return result,
        }
    }
}

pub(super) fn exact(fd: i32, mut bytes: &mut [u8]) -> Result<(), u32> {
    while !bytes.is_empty() {
        let count = read_some(fd, bytes)?;
        if count == 0 {
            return Err(EIO);
        }
        bytes = &mut bytes[count..];
    }
    Ok(())
}

pub(super) fn copy(from: i32, to: Option<i32>, mut size: u64) -> Result<(), u32> {
    let mut buffer = [0; 8192];
    while size != 0 {
        let length = size.min(buffer.len() as u64) as usize;
        exact(from, &mut buffer[..length])?;
        if let Some(fd) = to {
            write_all(fd, &buffer[..length])?;
        }
        size -= length as u64;
    }
    Ok(())
}

pub(super) struct Writer {
    fd: i32,
    block: Vec<u8>,
    block_size: usize,
}

impl Writer {
    pub fn new(fd: i32, block_size: usize) -> Self {
        Self {
            fd,
            block: Vec::with_capacity(block_size),
            block_size,
        }
    }

    pub fn bytes(&mut self, mut bytes: &[u8]) -> Result<(), u32> {
        while !bytes.is_empty() {
            let count = bytes.len().min(self.block_size - self.block.len());
            self.block.extend_from_slice(&bytes[..count]);
            bytes = &bytes[count..];
            if self.block.len() == self.block_size {
                write_all(self.fd, &self.block)?;
                self.block.clear();
            }
        }
        Ok(())
    }

    pub fn payload(&mut self, fd: i32, mut size: u64) -> Result<(), u32> {
        let mut block = [0; 8192];
        while size != 0 {
            let count = size.min(block.len() as u64) as usize;
            exact(fd, &mut block[..count])?;
            self.bytes(&block[..count])?;
            size -= count as u64;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), u32> {
        if self.block.is_empty() {
            return Ok(());
        }
        self.block.resize(self.block_size, 0);
        write_all(self.fd, &self.block)
    }
}
