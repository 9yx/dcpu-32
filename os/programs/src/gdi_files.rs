//! POSIX file adapter for guest GDI resources and metafile streams.

use crate::io::{number, write_all};
use dcpu32_gdi::font::{font_module_count, SessionFont, MAX_SESSION_FONTS};
use dcpu32_gdi::metafile::MetafileHandle;
use dcpu32_gdi::{DcHandle, Error, Gdi};
use dcpu32_user::ninep::{
    FontRecordHeader, FONT_CATALOG_PATH, FONT_COMMAND_BYTES, FONT_CONTROL_PATH, FONT_RECORD_BYTES,
};
use dcpu32_user::{
    close, getpid, open, open_mode, read, rename, unlink, EEXIST, EIO, ENAMETOOLONG, ENOENT,
    O_CREAT, O_EXCL, O_RDONLY, O_WRONLY, PATH_MAX,
};

const TEMPORARY_PREFIX: &[u8] = b".gdi-";
const PID_BUFFER_BYTES: usize = 20;
pub(crate) const TEMPORARY_NAME_BYTES: usize = TEMPORARY_PREFIX.len() + PID_BUFFER_BYTES + 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphicsFileError {
    Posix(u32),
    BufferTooSmall,
    Gdi(Error),
}

fn read_file(path: &[u8], output: &mut [u8]) -> Result<usize, GraphicsFileError> {
    let fd = open(path, O_RDONLY).map_err(GraphicsFileError::Posix)?;
    let result = (|| {
        let mut used = 0;
        while used < output.len() {
            let read = read(fd, &mut output[used..])?;
            if read == 0 {
                return Ok((used, false));
            }
            used += read;
        }
        Ok((used, read(fd, &mut [0])? != 0))
    })();
    let closed = close(fd);
    let (used, overflow) = result
        .and_then(|result| closed.map(|()| result))
        .map_err(GraphicsFileError::Posix)?;
    if overflow {
        Err(GraphicsFileError::BufferTooSmall)
    } else {
        Ok(used)
    }
}

/// Open the named NE module through POSIX and register it for the whole session.
pub fn add_font_resource(path: &[u8], storage: &mut [u8]) -> Result<u32, GraphicsFileError> {
    let used = read_file(path, storage)?;
    add_font_module(path, &storage[..used])
}

/// Register the font strikes from a module that the application already loaded.
pub fn add_font_module(name: &[u8], module: &[u8]) -> Result<u32, GraphicsFileError> {
    let count = font_module_count(module).map_err(GraphicsFileError::Gdi)?;
    if count != 0 {
        change_font_catalog(name, module)?;
    }
    Ok(count)
}

pub fn remove_font_resource(name: &[u8]) -> Result<bool, GraphicsFileError> {
    match change_font_catalog(name, &[]) {
        Ok(()) => Ok(true),
        Err(GraphicsFileError::Posix(ENOENT)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn change_font_catalog(name: &[u8], module: &[u8]) -> Result<(), GraphicsFileError> {
    if name.is_empty() || name.len() > PATH_MAX || name.contains(&0) {
        return Err(GraphicsFileError::Gdi(Error::InvalidParameter));
    }
    let module_bytes =
        u32::try_from(module.len()).map_err(|_| GraphicsFileError::Gdi(Error::Overflow))?;
    let mut header = [0; FONT_COMMAND_BYTES + PATH_MAX];
    header[..4].copy_from_slice(&(name.len() as u32).to_le_bytes());
    header[4..FONT_COMMAND_BYTES].copy_from_slice(&module_bytes.to_le_bytes());
    header[FONT_COMMAND_BYTES..FONT_COMMAND_BYTES + name.len()].copy_from_slice(name);
    let fd = open(FONT_CONTROL_PATH, O_WRONLY).map_err(GraphicsFileError::Posix)?;
    let result = write_all(fd, &header[..FONT_COMMAND_BYTES + name.len()])
        .and_then(|()| write_all(fd, module));
    let closed = close(fd);
    result.and(closed).map_err(GraphicsFileError::Posix)
}

/// Refresh the process's font catalog from the shared session. Scratch can
/// be reused as soon as the validated modules have been copied into GDI.
pub fn refresh_session_fonts(
    gdi: &mut Gdi<'_>,
    scratch: &mut [u8],
) -> Result<(), GraphicsFileError> {
    let fd = open(FONT_CATALOG_PATH, O_RDONLY).map_err(GraphicsFileError::Posix)?;
    let mut records = [(0, 0, 0); MAX_SESSION_FONTS];
    let result = read_font_catalog(fd, gdi, &mut records, scratch);
    let closed = close(fd).map_err(GraphicsFileError::Posix);
    let count = result.and_then(|count| closed.map(|()| count))?;
    let mut snapshot = [SessionFont::Cached(0); MAX_SESSION_FONTS];
    for ((id, start, length), entry) in records[..count].iter().copied().zip(&mut snapshot) {
        *entry = if length == 0 {
            SessionFont::Cached(id)
        } else {
            SessionFont::Module {
                id,
                bytes: &scratch[start..start + length],
            }
        };
    }
    gdi.replace_session_fonts(&snapshot[..count])
        .map_err(GraphicsFileError::Gdi)
}

fn read_font_catalog(
    fd: i32,
    gdi: &Gdi<'_>,
    records: &mut [(u32, usize, usize); MAX_SESSION_FONTS],
    storage: &mut [u8],
) -> Result<usize, GraphicsFileError> {
    let mut count = 0;
    let mut used = 0usize;
    let mut previous = 0;
    let mut header = [0; FONT_RECORD_BYTES];
    while read_exact(fd, &mut header)? {
        let entry = FontRecordHeader::decode(&header);
        if entry.id <= previous
            || entry.loads == 0
            || !(1..=PATH_MAX as u32).contains(&entry.name_bytes)
            || entry.module_bytes == 0
        {
            return Err(GraphicsFileError::Posix(EIO));
        }
        let record = records
            .get_mut(count)
            .ok_or(GraphicsFileError::Gdi(Error::Capacity))?;
        discard(fd, entry.name_bytes as usize)?;
        let length = entry.module_bytes as usize;
        if gdi.contains_session_font(entry.id) {
            discard(fd, length)?;
            *record = (entry.id, 0, 0);
        } else {
            let end = used
                .checked_add(length)
                .ok_or(GraphicsFileError::BufferTooSmall)?;
            let data = storage
                .get_mut(used..end)
                .ok_or(GraphicsFileError::BufferTooSmall)?;
            if !read_exact(fd, data)? {
                return Err(GraphicsFileError::Posix(EIO));
            }
            *record = (entry.id, used, length);
            used = end;
        }
        count += 1;
        previous = entry.id;
    }
    Ok(count)
}

fn read_exact(fd: i32, mut output: &mut [u8]) -> Result<bool, GraphicsFileError> {
    let mut started = false;
    while !output.is_empty() {
        let count = read(fd, output).map_err(GraphicsFileError::Posix)?;
        if count == 0 {
            return if started {
                Err(GraphicsFileError::Posix(EIO))
            } else {
                Ok(false)
            };
        }
        started = true;
        output = &mut output[count..];
    }
    Ok(true)
}

fn discard(fd: i32, mut count: usize) -> Result<(), GraphicsFileError> {
    let mut scratch = [0; 256];
    while count != 0 {
        let chunk = count.min(scratch.len());
        if !read_exact(fd, &mut scratch[..chunk])? {
            return Err(GraphicsFileError::Posix(EIO));
        }
        count -= chunk;
    }
    Ok(())
}

pub fn load_metafile<'a>(
    gdi: &mut Gdi<'a>,
    path: &[u8],
    storage: &'a mut [u8],
) -> Result<MetafileHandle, GraphicsFileError> {
    let used = read_file(path, storage)?;
    gdi.get_metafile(storage, used)
        .map_err(GraphicsFileError::Gdi)
}

pub fn save_metafile(
    gdi: &Gdi<'_>,
    metafile: MetafileHandle,
    path: &[u8],
) -> Result<(), GraphicsFileError> {
    let bytes = gdi
        .metafile_bytes(metafile)
        .map_err(GraphicsFileError::Gdi)?;
    save_file(path, bytes).map_err(GraphicsFileError::Posix)
}

/// Record to a named metafile. The drawing closure receives the recording DC.
/// A successful close publishes the file and returns its playable handle.
pub fn record_file_metafile<'a>(
    gdi: &mut Gdi<'a>,
    path: &[u8],
    storage: &'a mut [u8],
    draw: impl FnOnce(&mut Gdi<'a>, DcHandle) -> Result<(), Error>,
) -> Result<MetafileHandle, GraphicsFileError> {
    let mut temporary = [0; PATH_MAX];
    let (fd, length) =
        begin_file(path, &mut temporary, 0o666, O_WRONLY).map_err(GraphicsFileError::Posix)?;
    let temporary = &temporary[..length];
    let recorded = gdi.create_metafile(storage).and_then(|dc| {
        let closed = draw(gdi, dc).and_then(|()| gdi.close_metafile(dc));
        if closed.is_err() {
            let _ = gdi.abort_metafile(dc);
        }
        closed
    });
    let file = match recorded {
        Ok(file) => file,
        Err(error) => {
            let _ = finish_file(fd, temporary, None);
            return Err(GraphicsFileError::Gdi(error));
        }
    };
    let written = gdi
        .metafile_bytes(file)
        .map_err(GraphicsFileError::Gdi)
        .and_then(|bytes| write_all(fd, bytes).map_err(GraphicsFileError::Posix));
    let destination = written.is_ok().then_some(path);
    let finished = finish_file(fd, temporary, destination).map_err(GraphicsFileError::Posix);
    if let Err(error) = written.and(finished) {
        let _ = gdi.delete_metafile(file);
        return Err(error);
    }
    Ok(file)
}

fn save_file(path: &[u8], bytes: &[u8]) -> Result<(), u32> {
    let mut temporary = [0; PATH_MAX];
    let (fd, length) = begin_file(path, &mut temporary, 0o666, O_WRONLY)?;
    let written = write_all(fd, bytes);
    let destination = written.is_ok().then_some(path);
    let finished = finish_file(fd, &temporary[..length], destination);
    written.and(finished)
}

pub(crate) fn begin_file(
    path: &[u8],
    temporary: &mut [u8; PATH_MAX],
    mode: u32,
    access: u32,
) -> Result<(i32, usize), u32> {
    let directory = directory_end(path);
    let mut pid_buffer = [0; PID_BUFFER_BYTES];
    let pid = number(u64::from(getpid()?), &mut pid_buffer);
    let prefix = TEMPORARY_PREFIX;
    let end = directory
        .checked_add(prefix.len() + pid.len() + 2)
        .ok_or(ENAMETOOLONG)?;
    let temporary = temporary.get_mut(..end).ok_or(ENAMETOOLONG)?;
    temporary[..directory].copy_from_slice(&path[..directory]);
    temporary[directory..directory + prefix.len()].copy_from_slice(prefix);
    temporary[directory + prefix.len()..end - 2].copy_from_slice(pid);
    temporary[end - 2] = b'-';
    for suffix in b'0'..=b'9' {
        temporary[end - 1] = suffix;
        if temporary == path {
            continue;
        }
        match open_mode(temporary, access | O_CREAT | O_EXCL, mode) {
            Ok(fd) => return Ok((fd, end)),
            Err(EEXIST) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(EEXIST)
}

pub(crate) fn directory_end(path: &[u8]) -> usize {
    path.iter()
        .rposition(|&byte| byte == b'/')
        .map_or(0, |i| i + 1)
}

pub(crate) fn finish_file(
    fd: i32,
    temporary: &[u8],
    destination: Option<&[u8]>,
) -> Result<(), u32> {
    let closed = close(fd);
    let Some(path) = destination else {
        return closed.and(unlink(temporary));
    };
    let result = closed.and_then(|()| rename(temporary, path));
    if result.is_err() {
        let _ = unlink(temporary);
    }
    result
}
