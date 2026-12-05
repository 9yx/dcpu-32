//! Prepare compiled locale records before publishing them through POSIX files.

use alloc::vec::Vec;
use dcpu32_programs::{file_copy::split_name, io::write_all};
use dcpu32_user::{
    EINVAL, EISDIR, ENAMETOOLONG, ENOENT, ENOTDIR, O_CREAT, O_EXCL, O_WRONLY, PATH_MAX,
    chmod, close, current_umask, fchmod, fsync, lstat, open_mode,
    locale_data::{CTYPE_CATEGORY, DIRECTORY, valid_name},
    rename, rmdir, stat, stat::{S_IFDIR, S_IFMT}, temporary::mkdtemp, unlink,
};

use super::atomic_file;

const TEMPORARY: &[u8] = b".localedef.XXXXXX";

pub(super) fn install(
    destination: &[u8], records: &mut Vec<(&[u8], Vec<u8>)>, initial_ctype: Option<Vec<u8>>, installed: &mut usize,
) -> Result<(), u32> {
    let public = !destination.contains(&b'/');
    let path = if !public {
        let end = destination.iter().rposition(|&byte| byte != b'/').map_or(1, |index| index + 1);
        destination[..end].to_vec()
    } else {
        if !valid_name(destination) || matches!(destination, b"C" | b"POSIX") {
            return Err(EINVAL);
        }
        child(DIRECTORY, destination)?
    };
    let existing = match stat(&path) {
        Ok(info) if info.st_mode & S_IFMT == S_IFDIR => true,
        Ok(_) => return Err(ENOTDIR),
        Err(ENOENT) => false,
        Err(error) => return Err(error),
    };
    if !existing {
        if let Some(record) = initial_ctype {
            records.push((CTYPE_CATEGORY, record));
        }
    }
    let mut targets = Vec::with_capacity(records.len());
    for (category, _) in records.iter() {
        let target = child(&path, category)?;
        let mode = if existing {
            match lstat(&target) {
                Ok(info) if info.st_mode & S_IFMT == S_IFDIR => return Err(EISDIR),
                Ok(_) => stat(&target).ok().map(|file| file.st_mode & 0o777),
                Err(ENOENT) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        targets.push((target, mode.or(public.then_some(0o644))));
    }
    if let (true, [(target, mode)]) = (existing, targets.as_slice()) {
        atomic_file::publish(target, *mode, &records[0].1, TEMPORARY)?;
        *installed = 1;
        return Ok(());
    }

    let parent = if existing { path.as_slice() } else { split_name(&path).0 };
    let mut staging = child(parent, TEMPORARY)?;
    let mut staged = records.iter().map(|(category, _)| child(&staging, category))
        .collect::<Result<Vec<_>, _>>()?;
    mkdtemp(&mut staging)?;
    // mkdtemp changes the final six bytes of the directory name.
    for file in &mut staged {
        file[..staging.len()].copy_from_slice(&staging);
    }
    let result = (|| {
        chmod(&staging, 0o700)?;
        for ((file, (_, mode)), (_, record)) in staged.iter().zip(&targets).zip(records.iter()) {
            let fd = open_mode(file, O_WRONLY | O_CREAT | O_EXCL, 0o666)?;
            let result = write_all(fd, record).and_then(|()| mode.map_or(Ok(()), |mode| fchmod(fd, mode)))
                .and_then(|()| fsync(fd));
            let closed = close(fd);
            result.and(closed)?;
        }
        if existing {
            for (file, (target, _)) in staged.iter().zip(&targets) {
                rename(file, target)?;
                *installed += 1;
            }
        } else {
            let mode = if public { 0o755 } else { 0o777 & !current_umask()? };
            chmod(&staging, mode)?;
            rename(&staging, &path)?;
            *installed = records.len();
        }
        Ok(())
    })();
    if result.is_err() {
        for file in &staged[*installed..] {
            let _ = unlink(file);
        }
    }
    if existing || result.is_err() {
        let _ = rmdir(&staging);
    }
    result
}

fn child(parent: &[u8], name: &[u8]) -> Result<Vec<u8>, u32> {
    let separator = !parent.ends_with(b"/");
    let length = parent.len() + usize::from(separator) + name.len();
    if length >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    let mut path = Vec::with_capacity(length);
    path.extend_from_slice(parent);
    if separator { path.push(b'/'); }
    path.extend_from_slice(name);
    Ok(path)
}
