//! Byte-oriented pathname operations shared by guest utilities.

pub use dcpu32_user::path_component::parent_component;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod guest {
    use dcpu32_user::{
        chdir, close, fchdir, fstatat, openat, stat, stat::Stat, AT_FDCWD, EINVAL, ENAMETOOLONG,
        O_CLOEXEC, O_CLOFORK, O_DIRECTORY, O_SEARCH, PATH_MAX,
    };

    const FLAGS: u32 = O_SEARCH | O_DIRECTORY | O_CLOEXEC | O_CLOFORK;

    struct Directory(i32);

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = close(self.0);
        }
    }

    fn open_directory(base: i32, path: &[u8]) -> Result<Directory, u32> {
        if path.contains(&0) {
            return Err(EINVAL);
        }
        let start = if path.starts_with(b"/") { b"/" } else { b"." };
        let mut directory = Directory(openat(base, start, FLAGS, 0)?);
        for name in path.split(|&byte| byte == b'/').filter(|name| !name.is_empty()) {
            directory = Directory(openat(directory.0, name, FLAGS, 0)?);
        }
        Ok(directory)
    }

    pub(crate) fn enter_directory(path: &[u8]) -> Result<(), u32> {
        if path.len() < PATH_MAX {
            return chdir(path);
        }
        let directory = open_directory(AT_FDCWD, path)?;
        fchdir(directory.0)
    }

    pub(crate) fn directory_stat(path: &[u8]) -> Result<Stat, u32> {
        if path.len() < PATH_MAX {
            return stat(path);
        }
        let end = path.iter().rposition(|&byte| byte != b'/').map_or(0, |last| last + 1);
        let path = &path[..end];
        if let Some(slash) = path.iter().rposition(|&byte| byte == b'/') {
            let parent = open_directory(AT_FDCWD, &path[..=slash])?;
            fstatat(parent.0, &path[slash + 1..], 0)
        } else {
            stat(if path.is_empty() { b"/" } else { path })
        }
    }

    /// Access a descendant path, resolving its parent a component at a time
    /// if the complete name cannot be passed to the filesystem.
    pub fn with_path_at<T>(
        path: &[u8], access: impl FnMut(i32, &[u8]) -> Result<T, u32>,
    ) -> Result<T, u32> {
        with_path_from(AT_FDCWD, path, access)
    }

    /// Resolve a potentially long path relative to the supplied directory.
    pub fn with_path_from<T>(
        base: i32, path: &[u8], mut access: impl FnMut(i32, &[u8]) -> Result<T, u32>,
    ) -> Result<T, u32> {
        match access(base, path) {
            Err(ENAMETOOLONG) => (),
            result => return result,
        }
        let last = path.iter().rposition(|&byte| byte != b'/').ok_or(ENAMETOOLONG)?;
        let (parent, name) = match path[..last].iter().rposition(|&byte| byte == b'/') {
            Some(slash) => path.split_at(slash + 1),
            None => (b".".as_slice(), path),
        };
        let directory = open_directory(base, parent)?;
        access(directory.0, name)
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) use guest::{directory_stat, enter_directory};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use guest::{with_path_at, with_path_from};

/// Build an absolute logical path, checking each directory discarded by `..`.
/// Reserve the final byte for the pathname terminator.
pub fn logical_path(
    old: &[u8], path: &[u8], out: &mut [u8],
    mut require_directory: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<usize, u32> {
    use dcpu32_user::ENAMETOOLONG;

    if out.len() < 2 || (!path.starts_with(b"/") && old.len() >= out.len()) {
        return Err(ENAMETOOLONG);
    }
    out[0] = b'/';
    let mut len = 1;
    if !path.starts_with(b"/") && !old.is_empty() {
        out[..old.len()].copy_from_slice(old);
        len = old.len();
        while len > 1 && out[len - 1] == b'/' { len -= 1; }
    }
    for part in path.split(|&b| b == b'/') {
        match part {
            b"" | b"." => (),
            b".." => {
                require_directory(&out[..len])?;
                len = out[..len].iter().rposition(|&b| b == b'/').unwrap_or(0).max(1);
                while len > 1 && out[len - 1] == b'/' { len -= 1; }
            }
            name => {
                let separator = usize::from(len > 1);
                let end = len + separator + name.len();
                if end >= out.len() { return Err(ENAMETOOLONG); }
                if separator != 0 { out[len] = b'/'; }
                out[len + separator..end].copy_from_slice(name);
                len = end;
            }
        }
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::parent_component;

    #[test]
    fn logical_parent_checks_the_discarded_directory() {
        let mut out = [0; 32];
        let count = super::logical_path(b"/a/link", b"./child//../file", &mut out, |dir| {
            assert_eq!(dir, b"/a/link/child");
            Ok(())
        }).unwrap();
        assert_eq!(&out[..count], b"/a/link/file");
        assert_eq!(super::logical_path(b"/a", b"missing/..", &mut out, |_| Err(2)), Err(2));
    }

    #[test]
    fn stops_before_root_or_a_single_relative_component() {
        for path in [b"".as_slice(), b"/", b"///", b"//leaf/", b"name///"] {
            assert_eq!(parent_component(path), None);
        }
    }

    #[test]
    fn preserves_literal_components_and_non_utf8_names() {
        let path = b"//a//\xff/../leaf///";
        let parent = parent_component(path).unwrap();
        assert_eq!(parent, b"//a//\xff/..");
        assert_eq!(parent_component(parent), Some(b"//a//\xff".as_slice()));
    }
}

pub fn split_name(path: &[u8]) -> (&[u8], &[u8]) {
    let Some(end) = path.iter().rposition(|&byte| byte != b'/').map(|index| index + 1) else {
        return (b"/", b".");
    };
    match path[..end].iter().rposition(|&byte| byte == b'/') {
        Some(slash) => (&path[..=slash], &path[slash + 1..end]),
        None => (b".", &path[..end]),
    }
}
