use core::{ptr, slice};

use super::{elf::Image, Error};
use crate::{
    close, fstat, open,
    stat::{Stat, S_IFMT, S_IFREG},
    vm::{self, MAP_ANONYMOUS, MAP_PRIVATE, PAGE_SIZE, PROT_EXEC, PROT_NONE, PROT_READ, PROT_WRITE},
    O_CLOEXEC, O_NONBLOCK, O_RDONLY,
};

pub(super) struct File(i32);

impl File {
    pub fn open(path: &[u8]) -> Result<(Self, Stat), Error> {
        let file = Self(open(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK).map_err(Error::System)?);
        let info = fstat(file.0).map_err(Error::System)?;
        if info.st_mode & S_IFMT != S_IFREG || info.st_size <= 0 {
            return Err(Error::InvalidImage);
        }
        Ok((file, info))
    }
}
impl Drop for File {
    fn drop(&mut self) { let _ = close(self.0); }
}

struct Mapping {
    pointer: *mut u8,
    length: usize,
}

impl Mapping {
    fn new(fd: i32, length: usize, protection: u32) -> Result<Self, Error> {
        let flags = MAP_PRIVATE | if fd < 0 { MAP_ANONYMOUS } else { 0 };
        let pointer = unsafe { vm::mmap(ptr::null_mut(), length, protection, flags, fd, 0) }
            .map_err(Error::System)?;
        Ok(Self { pointer, length })
    }

    fn protect(&self, offset: usize, length: usize, mode: u32) -> Result<(), Error> {
        if length == 0 { return Ok(()); }
        if offset.checked_add(length).is_none_or(|end| end > self.length) {
            return Err(Error::InvalidImage);
        }
        // No Rust references to these pages survive the staging scope.
        unsafe { vm::mprotect(self.pointer.add(offset), length, mode) }.map_err(Error::System)
    }

    fn bytes(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.pointer, self.length) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = unsafe { vm::munmap(self.pointer, self.length) };
    }
}

/// A loaded ELF32 shared object. Dropping it invalidates its exported addresses.
pub struct Library {
    image: Mapping,
    source: Mapping,
    bias: u32,
    registered: Option<u32>,
}

impl Library {
    /// Load a library without strong imports through the process filesystem.
    pub fn open(path: &[u8]) -> Result<Self, Error> {
        Self::open_with(path, |_| None)
    }

    /// Resolve imports from a caller-owned symbol scope. The resolver is
    /// called before any executable pages in the new object are published.
    pub fn open_with(path: &[u8], mut resolve: impl FnMut(&[u8]) -> Option<u32>) -> Result<Self, Error> {
        let (file, info) = File::open(path)?;
        let mut library = Self::prepare(file, info)?;
        if library.needed()?.next().is_some() {
            return Err(Error::Unsupported);
        }
        library.link(path, |name, defined| if defined { None } else { resolve(name) })?;
        Ok(library)
    }

    pub(super) fn prepare(file: File, info: Stat) -> Result<Self, Error> {
        let length = usize::try_from(info.st_size).map_err(|_| Error::InvalidImage)?;
        let source = Mapping::new(file.0, length, PROT_READ)?;
        drop(file);
        let elf = Image::parse(source.bytes())?;
        let span = elf.end - elf.start;
        let length = span.checked_add(elf.alignment - PAGE_SIZE).ok_or(Error::InvalidImage)? as usize;
        let image = Mapping::new(-1, length, PROT_READ | PROT_WRITE)?;
        let address = image.pointer as u32;
        // The entire span and the slack stay reserved while protections are set.
        let padding = (elf.start.wrapping_sub(address) & (elf.alignment - 1)) as usize;
        let bias = address.wrapping_add(padding as u32).wrapping_sub(elf.start);
        {
            let staging = unsafe { slice::from_raw_parts_mut(image.pointer.add(padding), span as usize) };
            for segment in elf.segments() {
                let start = (segment.address - elf.start) as usize;
                let data = segment.file(&elf);
                staging[start..start + data.len()].copy_from_slice(data);
            }
        }
        Ok(Self { image, source, bias, registered: None })
    }

    pub(super) fn needed(&self) -> Result<impl Iterator<Item = Result<&[u8], Error>>, Error> {
        Ok(Image::parse(self.source.bytes())?.needed())
    }

    pub(super) fn link(&mut self, path: &[u8], resolve: impl FnMut(&[u8], bool) -> Option<u32>) -> Result<(), Error> {
        let elf = Image::parse(self.source.bytes())?;
        let image = &mut self.image;
        let padding = (self.bias.wrapping_add(elf.start) - image.pointer as u32) as usize;
        let length = image.length;
        {
            let span = (elf.end - elf.start) as usize;
            let staging = unsafe { slice::from_raw_parts_mut(image.pointer.add(padding), span) };
            elf.relocate(staging, self.bias, resolve)?;
        }
        let mut previous = 0;
        for segment in elf.segments() {
            let first = padding + ((segment.address & !(PAGE_SIZE - 1)) - elf.start) as usize;
            let end = (padding + (segment.address - elf.start) as usize + segment.size as usize)
                .next_multiple_of(PAGE_SIZE as usize);
            image.protect(previous, first - previous, PROT_NONE)?;
            let mode = PROT_READ
                | if segment.flags & 1 != 0 { PROT_EXEC } else { 0 }
                | if segment.flags & 2 != 0 { PROT_WRITE } else { 0 };
            image.protect(first, end - first, mode)?;
            previous = end;
        }
        image.protect(previous, length - previous, PROT_NONE)?;
        // Publish the exact relocated image, including loads that precede attach.
        use dcpu32_os_abi::profile::{image_hash, Module, MODULE_LOAD};
        if let Some(image_hash) = image_hash(self.source.bytes()) {
            let start = self.bias.wrapping_add(elf.start);
            let mut module = Module { start, end: self.bias.wrapping_add(elf.end),
                bias: self.bias, image_hash, ..Module::EMPTY };
            let mut canonical = [0; crate::PATH_MAX];
            let path = crate::realpath(path, &mut canonical).unwrap_or(path);
            if path.len() < module.path.len() { module.path[..path.len()].copy_from_slice(path); }
            let result = crate::transport::invoke(MODULE_LOAD, core::ptr::addr_of!(module) as u32, [0; 4]);
            if result.status == 0 { self.registered = Some(start); }
        }
        Ok(())
    }

    pub(super) fn describe(&self, address: u32) -> Result<Option<super::elf::Address<'_>>, Error> {
        Image::parse(self.source.bytes())?.describe(address, self.bias)
    }

    /// Look up a dynamic export. Invoking a function or dereferencing its
    /// address requires the caller to know the symbol's type and lifetime.
    pub fn symbol(&self, name: &[u8]) -> Result<Option<*mut u8>, Error> {
        Image::parse(self.source.bytes())?.lookup(name, self.bias).map(|result| result.map(|address| address as *mut u8))
    }
}


impl Drop for Library {
    fn drop(&mut self) {
        if let Some(start) = self.registered {
            crate::transport::invoke(dcpu32_os_abi::profile::MODULE_UNLOAD, start, [0; 4]);
        }
    }
}
