//! Split a launcher line into argv. Expansion belongs to an explicitly launched shell.

extern crate alloc;

use alloc::vec::Vec;

pub fn words(input: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut args = Vec::new();
    let mut word = Vec::new();
    let mut started = false;
    let mut quote = None;
    let mut input = input.iter().copied();
    while let Some(byte) = input.next() {
        match (quote, byte) {
            (Some(current), byte) if byte == current => quote = None,
            (None, b'\'' | b'"') => { started = true; quote = Some(byte); }
            (None | Some(b'"'), b'\\') => {
                started = true;
                word.push(input.next()?);
            }
            (None, byte) if byte.is_ascii_whitespace() => {
                if started { args.push(core::mem::take(&mut word)); }
                started = false;
            }
            _ => { started = true; word.push(byte); }
        }
    }
    if quote.is_some() { return None; }
    if started { args.push(word); }
    Some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_argv_boundaries_and_handles_literal_shell_characters() {
        let args = words(br#"a "/long name" '' a\ b 'r\s' $(x) "#).unwrap();
        let args: Vec<_> = args.iter().map(Vec::as_slice).collect();
        assert_eq!(args, [b"a".as_slice(), b"/long name", b"", b"a b", br"r\s", b"$(x)"]);
        assert!(words(br#"program "unterminated"#).is_none());
        assert!(words(b"program \\").is_none());
    }
}
