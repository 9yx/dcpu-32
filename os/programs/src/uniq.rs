//! Selection of the comparison key for POSIX uniq.

use dcpu32_user::encoding::conversion::LocaleCodeset;

/// Return the key's byte offset. The classifier returns the first character's
/// width and whether it is blank for each nonempty slice.
pub fn key_start(
    mut line: &[u8], fields: u64, characters: u64, codeset: LocaleCodeset,
    classify: impl Fn(&[u8]) -> (usize, bool),
) -> usize {
    let length = line.len();
    for _ in 0..fields {
        for blank in [true, false] {
            while !line.is_empty() {
                let (width, is_blank) = classify(line);
                if is_blank != blank { break; }
                line = &line[width..];
            }
        }
        if line.is_empty() { break; }
    }
    length - line.len() + codeset.byte_offset(line, characters.min(line.len() as u64) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_locale_fields_before_counting_characters() {
        let line = "first\u{2003}ékey".as_bytes();
        let classify = |bytes: &[u8]| {
            (LocaleCodeset::UTF8.first_character_width(bytes), bytes.starts_with("\u{2003}".as_bytes()))
        };
        assert_eq!(&line[key_start(line, 1, 2, LocaleCodeset::UTF8, classify)..], b"key");
        assert_eq!(key_start(line, 1, u64::MAX, LocaleCodeset::UTF8, classify), line.len());
        assert_eq!(key_start(line, u64::MAX, 0, LocaleCodeset::UTF8, classify), line.len());
    }
}
