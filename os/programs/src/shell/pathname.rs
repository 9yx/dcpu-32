//! Directory lookup for pathname expansion through the guest POSIX interface.
use super::syntax::{Error, Pattern};
use dcpu32_user::{
    close, dirent::DirEntry, lstat, open, read_dir, stat,
    stat::{S_IFDIR, S_IFMT},
    O_CLOEXEC, O_DIRECTORY, O_RDONLY, PATH_MAX,
};

type Emit<'a> = dyn FnMut(&[u8]) -> Result<(), Error> + 'a;

pub(super) fn lookup(pattern: Pattern<'_>, emit: &mut Emit<'_>) -> Result<(), Error> {
    // An unquoted backslash produced by an expansion escapes the next byte
    // in the pattern. If no match is found the caller still has the original.
    let mut bytes = [0; PATH_MAX - 1];
    let mut quoted = [0; (PATH_MAX - 1).div_ceil(8)];
    let mut len = 0;
    let mut escape = false;
    for (index, &byte) in pattern.bytes().iter().enumerate() {
        if !escape && byte == b'\\' && pattern.unquoted(index) && index + 1 < pattern.bytes().len() {
            escape = true;
            continue;
        }
        let Some(dest) = bytes.get_mut(len) else { return Ok(()); };
        *dest = byte;
        if escape || !pattern.unquoted(index) {
            quoted[len / 8] |= 1 << (len % 8);
        }
        len += 1;
        escape = false;
    }
    let pattern = Pattern::new(&bytes[..len], &quoted);
    let Some(component) = next_wildcard(pattern, 0) else { return Ok(()); };
    let mut path = [0; PATH_MAX - 1];
    path[..component.start].copy_from_slice(&bytes[..component.start]);
    let mut entries = [DirEntry::EMPTY; 8];
    scan(pattern, component, &mut path, component.start, &mut entries, emit)
}

#[derive(Clone, Copy)]
struct Component {
    start: usize,
    end: usize,
}

fn next_wildcard(pattern: Pattern<'_>, mut at: usize) -> Option<Component> {
    let bytes = pattern.bytes();
    while at < bytes.len() {
        let end = bytes[at..].iter().position(|&byte| byte == b'/')
            .map_or(bytes.len(), |offset| at + offset);
        if pattern.slice(at, end).has_wildcard() {
            return Some(Component { start: at, end });
        }
        at = end + 1;
    }
    None
}

fn scan(
    pattern: Pattern<'_>,
    component: Component,
    path: &mut [u8],
    prefix: usize,
    entries: &mut [DirEntry],
    emit: &mut Emit<'_>,
) -> Result<(), Error> {
    let directory = if prefix == 0 { b".".as_slice() } else { &path[..prefix] };
    let Ok(fd) = open(directory, O_RDONLY | O_DIRECTORY | O_CLOEXEC) else {
        return Ok(());
    };
    let result = (|| {
        let bytes = pattern.bytes();
        let name_pattern = pattern.slice(component.start, component.end);
        let next = next_wildcard(pattern, component.end);
        let suffix = &bytes[component.end..next.map_or(bytes.len(), |part| part.start)];
        // A branching entry reuses the buffer for its child. A final
        // wildcard can consume a batch from the directory in one request.
        let batch = if next.is_some() { 1 } else { entries.len() };
        loop {
            let count = read_dir(fd, &mut entries[..batch], 0).unwrap_or(0);
            if count == 0 {
                return Ok(());
            }
            for index in 0..count {
                let name = entries[index].name();
                if matches!(name, b"." | b"..")
                    || (name.starts_with(b".") && !name_pattern.bytes().starts_with(b"."))
                    || !name_pattern.matches(name)
                {
                    continue;
                }
                let after_name = prefix + name.len();
                let end = after_name + suffix.len();
                let Some(slot) = path.get_mut(prefix..end) else { continue; };
                slot[..name.len()].copy_from_slice(name);
                path[after_name..end].copy_from_slice(suffix);
                if let Some(next) = next {
                    scan(pattern, next, path, end, entries, emit)?;
                } else if exists(&path[..end], suffix) {
                    emit(&path[..end])?;
                }
            }
        }
    })();
    let _ = close(fd);
    result
}

fn exists(path: &[u8], suffix: &[u8]) -> bool {
    if suffix.is_empty() {
        return true;
    }
    if suffix.ends_with(b"/") {
        return stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR);
    }
    // An existing symlink is a name even if its final target is missing.
    lstat(path).is_ok()
}
