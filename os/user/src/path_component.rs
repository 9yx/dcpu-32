//! Lexical pathname components for libc and guest utilities.

/// Return the last nonempty component, ignoring trailing separators.
pub fn last_component(path: &[u8]) -> Option<&[u8]> {
    let end = path.iter().rposition(|&byte| byte != b'/')?;
    path[..=end].rsplit(|&byte| byte == b'/').next()
}

/// Return the prefix ending in the preceding component, if one exists.
/// Keep internal separators and literal dot components for filesystem lookup.
pub fn parent_component(path: &[u8]) -> Option<&[u8]> {
    let last = path.iter().rposition(|&byte| byte != b'/')?;
    let slash = path[..last].iter().rposition(|&byte| byte == b'/')?;
    let end = path[..slash].iter().rposition(|&byte| byte != b'/')?;
    Some(&path[..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_components_keep_non_utf8_and_literal_parents() {
        let path = b"//a//\xff/../leaf///";
        assert_eq!(last_component(path), Some(b"leaf".as_slice()));
        assert_eq!(parent_component(path), Some(b"//a//\xff/..".as_slice()));
        assert_eq!(last_component(b"a/.//"), Some(b".".as_slice()));
        assert_eq!(last_component(b"a/.."), Some(b"..".as_slice()));
        assert_eq!(last_component(b"///"), None);
        assert_eq!(last_component(b""), None);
        assert_eq!(parent_component(b"//leaf"), None);
    }
}
