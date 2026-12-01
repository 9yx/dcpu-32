//! Byte-oriented pathname operations shared by guest utilities.

/// Return the prefix ending in the preceding component, if one exists.
/// Keep internal separators and literal dot components for filesystem lookup.
pub fn parent_component(path: &[u8]) -> Option<&[u8]> {
    let last = path.iter().rposition(|&byte| byte != b'/')?;
    let slash = path[..last].iter().rposition(|&byte| byte == b'/')?;
    let end = path[..slash].iter().rposition(|&byte| byte != b'/')?;
    Some(&path[..=end])
}

/// Build an absolute logical path, checking each directory discarded by `..`.
/// Reserve the final byte for the pathname terminator.
pub fn logical_path(
    old: &[u8], path: &[u8], out: &mut [u8],
    mut searchable: impl FnMut(&[u8]) -> Result<(), u32>,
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
                searchable(&out[..len])?;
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
