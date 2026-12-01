//! Byte-oriented pathname operations shared by guest utilities.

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
    use super::parent_component;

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
