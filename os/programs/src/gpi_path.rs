//! Resolve OS/2 module names in the guest POSIX namespace.

/// Read the LIBPATH directive from an OS/2 CONFIG.SYS file.
pub fn os2_libpath(config: &[u8]) -> Option<&[u8]> {
    config
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let equals = line.iter().position(|&b| b == b'=')?;
            line[..equals]
                .trim_ascii()
                .eq_ignore_ascii_case(b"LIBPATH")
                .then(|| line[equals + 1..].trim_ascii())
        })
        .last()
}

/// Resolve an OS/2 module name through the calling process's POSIX namespace.
pub fn open_os2_module<T>(
    name: &[u8],
    libpath: &[u8],
    mut open: impl FnMut(&[u8]) -> Result<T, u32>,
) -> Result<T, u32> {
    use dcpu32_user::{EINVAL, ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX};
    let separator = |b: &u8| matches!(*b, b'/' | b'\\');
    let leaf = name.rsplit(separator).next().unwrap_or_default();
    if leaf.is_empty() || name.contains(&0) {
        return Err(EINVAL);
    }
    let extension: &[u8] = if leaf.contains(&b'.') { b"" } else { b".DLL" };
    let mut buffer = [0; PATH_MAX];
    let mut candidate = |dir: &[u8]| {
        let slash = !dir.is_empty() && !dir.last().is_some_and(separator);
        let mut len = 0;
        for part in [dir, if slash { b"/" } else { b"" }, name, extension] {
            if part.len() >= PATH_MAX - len {
                return Err(ENAMETOOLONG);
            }
            for &b in part {
                if b == 0 {
                    return Err(EINVAL);
                }
                buffer[len] = if b == b'\\' { b'/' } else { b };
                len += 1;
            }
        }
        open(&buffer[..len])
    };
    if name.iter().any(separator) {
        return candidate(b"");
    }
    let mut missing = ENOENT;
    for dir in libpath
        .split(|&b| b == b';')
        .map(<[u8]>::trim_ascii)
        .filter(|dir| !dir.is_empty())
    {
        match candidate(dir) {
            Err(ENOENT | ENOTDIR) => (),
            Err(ENAMETOOLONG) => missing = ENAMETOOLONG,
            result => return result,
        }
    }
    Err(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_user::{EACCES, ENAMETOOLONG, ENOENT, PATH_MAX};

    #[test]
    fn config_supplies_ordered_guest_paths() {
        let path =
            os2_libpath(b"REM LIBPATH=ignored\r\n LibPath = /missing;\\OS2\\DLL; \r\n").unwrap();
        let mut seen = 0;
        assert_eq!(
            open_os2_module(b"FONTS", path, |name| {
                seen += 1;
                if seen == 1 {
                    assert_eq!(name, b"/missing/FONTS.DLL");
                    Err(ENOENT)
                } else {
                    assert_eq!(name, b"/OS2/DLL/FONTS.DLL");
                    Ok(17)
                }
            }),
            Ok(17)
        );
        assert_eq!(seen, 2);
    }

    #[test]
    fn explicit_paths_bypass_search_and_errors_are_preserved() {
        assert_eq!(
            open_os2_module(b"dir\\font.fon", b"/unused", |p| {
                assert_eq!(p, b"dir/font.fon");
                Ok(1)
            }),
            Ok(1)
        );
        assert_eq!(
            open_os2_module(b"FONT", b"/private;/other", |p| {
                assert_eq!(p, b"/private/FONT.DLL");
                Err::<(), _>(EACCES)
            }),
            Err(EACCES)
        );
        assert_eq!(
            open_os2_module(&[b'a'; PATH_MAX], b"/", |_| Ok(())),
            Err(ENAMETOOLONG)
        );
    }
}
