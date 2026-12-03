//! POSIX pathname, metadata, and replacement handling for compression utilities.
use alloc::vec::Vec;
use dcpu32_programs::io::{read_confirmation, write_all};
use dcpu32_user::{
    EACCES, ENOENT, EPERM, O_NONBLOCK, O_RDONLY, PATH_MAX,
    close, fchmod, fchown, fstat, fsync, futimens, isatty, link, lstat,
    open, realpath, rename, unlink,
    stat::{S_IFMT, S_IFREG, Stat}, temporary::mkstemp,
};
use super::{Algorithm, Counts, Failure, Mode, Options, transform};

pub(super) fn process(path: &[u8], options: &Options) -> Result<Counts, Failure> {
    if path == b"-" { return transform(0, 1, options); }
    if options.stdout {
        let fd = open(path, O_RDONLY).map_err(|_| Failure::Error(b"cannot open input"))?;
        let result = transform(fd, 1, options);
        let closed = close(fd).map_err(|_| Failure::Error(b"cannot close input"));
        return result.and_then(|counts| closed.map(|()| counts));
    }
    let (source, destination) = paths(path, options)?;
    replace(&source, &destination, options)
}

fn paths(path: &[u8], options: &Options) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    if options.mode == Mode::Compress {
        let suffix: &[u8] = match options.algorithm {
            Algorithm::Lzw => b".Z",
            Algorithm::Gzip => b".gz",
            Algorithm::Unknown => unreachable!(),
        };
        return Ok((path.to_vec(), [path, suffix].concat()));
    }
    if let Some(base) = path.strip_suffix(b".Z").or_else(|| path.strip_suffix(b".gz")) {
        if base.is_empty() || base.ends_with(b"/") {
            return Err(Failure::Error(b"invalid output pathname"));
        }
        Ok((path.to_vec(), base.to_vec()))
    } else {
        Ok(([path, b".Z"].concat(), path.to_vec()))
    }
}

fn replace(source: &[u8], destination: &[u8], options: &Options) -> Result<Counts, Failure> {
    let source_node = lstat(source).map_err(|_| Failure::Error(b"cannot stat input"))?;
    let input = open(source, O_RDONLY | O_NONBLOCK)
        .map_err(|_| Failure::Error(b"cannot open input"))?;
    let mut input_open = true;
    let mut temporary = Vec::new();
    let mut owns_temporary = false;
    let result = (|| {
        let info = fstat(input).map_err(|_| Failure::Error(b"cannot stat input"))?;
        if info.st_mode & S_IFMT != S_IFREG {
            return Err(Failure::Error(b"input is not a regular file"));
        }
        if info.st_nlink > 1 {
            return Err(Failure::Error(b"input has multiple hard links"));
        }
        let (output, template) = output_paths(destination)?;
        let overwrite = match lstat(&output) {
            Ok(node) if same_file(&node, &info) => return Err(Failure::Error(b"input and output are the same file")),
            Ok(_) if options.force => true,
            Ok(_) if isatty(0).unwrap_or(false) => {
                write_all(2, &output).and_then(|()| write_all(2, b": overwrite? "))
                    .map_err(|_| Failure::Error(b"cannot write prompt"))?;
                if !read_confirmation().unwrap_or(false) {
                    return Err(Failure::Error(b"output was not overwritten"));
                }
                true
            }
            Ok(_) => return Err(Failure::Error(b"output already exists")),
            Err(ENOENT) => false,
            Err(_) => return Err(Failure::Error(b"cannot stat output")),
        };
        temporary = template;
        let fd = mkstemp(&mut temporary).map_err(|_| Failure::Error(b"cannot create temporary output"))?;
        owns_temporary = true;
        let result = transform(input, fd, options).and_then(|counts| {
            if options.mode == Mode::Compress && !options.force && counts.output >= counts.input {
                return Err(Failure::NoSavings(counts));
            }
            preserve(fd, &info).map_err(|_| Failure::Error(b"cannot preserve file metadata"))?;
            fsync(fd).map_err(|_| Failure::Error(b"cannot synchronize output"))?;
            let node = fstat(fd).map_err(|_| Failure::Error(b"cannot stat output"))?;
            Ok((counts, node))
        });
        let closed = close(fd).map_err(|_| Failure::Error(b"cannot close output"));
        let (counts, output_node) = result.and_then(|output| closed.map(|()| output))?;
        let latest = lstat(source).map_err(|_| Failure::Error(b"input entry changed"))?;
        let latest_data = fstat(input).map_err(|_| Failure::Error(b"cannot stat input"))?;
        if !same_file(&source_node, &latest) || latest_data.st_size != info.st_size
            || latest_data.st_mtim != info.st_mtim
        {
            return Err(Failure::Error(b"input changed during conversion"));
        }
        input_open = false;
        close(input).map_err(|_| Failure::Error(b"cannot close input"))?;
        let publish = if overwrite { rename } else { link };
        publish(&temporary, &output).map_err(|_| Failure::Error(b"cannot publish output"))?;
        owns_temporary = !overwrite;
        if unlink(source).is_err() {
            if !options.force && lstat(&output).is_ok_and(|node| same_file(&node, &output_node)) {
                let _ = unlink(&output);
            }
            return Err(Failure::Error(b"cannot remove input"));
        }
        Ok(counts)
    })();
    if input_open {
        let _ = close(input);
    }
    if owns_temporary {
        let _ = unlink(&temporary);
    }
    result
}

fn same_file(left: &Stat, right: &Stat) -> bool {
    left.st_dev == right.st_dev && left.st_ino == right.st_ino
}

fn output_paths(destination: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    let (parent, name) = match destination.iter().rposition(|&byte| byte == b'/') {
        Some(0) => (b"/".as_slice(), &destination[1..]),
        Some(split) => (&destination[..split], &destination[split + 1..]),
        None => (b".".as_slice(), destination),
    };
    if name.is_empty() || matches!(name, b"." | b"..") {
        return Err(Failure::Error(b"invalid output pathname"));
    }
    let mut buffer = [0; PATH_MAX];
    let resolved = realpath(parent, &mut buffer).map_err(|_| Failure::Error(b"cannot resolve output directory"))?;
    let mut prefix = resolved.to_vec();
    if !prefix.ends_with(b"/") { prefix.push(b'/'); }
    Ok(([prefix.as_slice(), name].concat(), [prefix.as_slice(), b".compress.XXXXXX"].concat()))
}

fn preserve(fd: i32, source: &Stat) -> Result<(), u32> {
    let mut mode = source.st_mode & 0o7777;
    let destination = fstat(fd)?;
    if (destination.st_uid, destination.st_gid) != (source.st_uid, source.st_gid) {
        match fchown(fd, source.st_uid, source.st_gid) {
            Ok(()) => {}
            Err(EPERM | EACCES) => mode &= 0o777,
            Err(error) => return Err(error),
        }
    }
    fchmod(fd, mode)?;
    futimens(fd, Some([source.st_atim, source.st_mtim]))
}
