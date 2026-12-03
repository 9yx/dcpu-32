use dcpu32_user::{EINTR, EINVAL, EIO, read, write};

const BLOCK: usize = 8192;

pub(super) struct Input {
    fd: i32,
    block: [u8; BLOCK],
    next: usize,
    end: usize,
    pub total: u64,
}

impl Input {
    pub fn new(fd: i32) -> Self {
        Self { fd, block: [0; BLOCK], next: 0, end: 0, total: 0 }
    }

    pub fn available(&mut self) -> Result<&[u8], u32> {
        if self.next == self.end {
            let count = loop {
                match read(self.fd, &mut self.block) {
                    Err(EINTR) => {}
                    result => break result?,
                }
            };
            self.next = 0;
            self.end = count;
        }
        Ok(&self.block[self.next..self.end])
    }

    pub fn consume(&mut self, count: usize) {
        self.next += count;
        self.total += count as u64;
    }

    pub fn byte(&mut self) -> Result<Option<u8>, u32> {
        let byte = self.available()?.first().copied();
        if byte.is_some() { self.consume(1); }
        Ok(byte)
    }

    pub fn required(&mut self) -> Result<u8, u32> {
        self.byte()?.ok_or(EINVAL)
    }
}

pub(super) struct Output {
    fd: i32,
    block: [u8; BLOCK],
    used: usize,
    pub total: u64,
}

impl Output {
    pub fn new(fd: i32) -> Self {
        Self { fd, block: [0; BLOCK], used: 0, total: 0 }
    }

    pub fn bytes(&mut self, mut bytes: &[u8]) -> Result<(), u32> {
        while !bytes.is_empty() {
            let length = bytes.len().min(self.block.len() - self.used);
            self.block[self.used..self.used + length].copy_from_slice(&bytes[..length]);
            self.used += length;
            self.total += length as u64;
            bytes = &bytes[length..];
            if self.used == self.block.len() { self.flush()?; }
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), u32> {
        let mut bytes = &self.block[..self.used];
        while !bytes.is_empty() {
            match write(self.fd, bytes) {
                Ok(0) => return Err(EIO),
                Ok(count) => bytes = &bytes[count..],
                Err(EINTR) => {}
                Err(error) => return Err(error),
            }
        }
        self.used = 0;
        Ok(())
    }
}
