//! POSIX option parsing shared by the C runtime and the shell.

#[cfg(any(target_arch = "dcpu32", test))]
pub(crate) struct Suboption {
    pub end: usize,
    pub equals: Option<usize>,
    pub has_next: bool,
}

/// Find delimiters in just the first field of a NUL-terminated option string.
#[cfg(any(target_arch = "dcpu32", test))]
pub(crate) fn suboption(mut byte_at: impl FnMut(usize) -> u8) -> Suboption {
    let mut end = 0;
    let mut equals = None;
    loop {
        match byte_at(end) {
            end_marker @ (0 | b',') => {
                return Suboption { end, equals, has_next: end_marker == b',' };
            }
            b'=' if equals.is_none() => equals = Some(end),
            _ => {}
        }
        end += 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Next,
    Within(usize),
    Finished,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Found(u8, Option<&'a [u8]>),
    Unknown(u8),
    Missing(u8),
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Step<'a> {
    pub index: usize,
    pub cursor: Cursor,
    pub outcome: Outcome<'a>,
}

/// Scan one option starting at the one-based index into the arguments after
/// the program name. An absent argument is reported by `argument` as `None`.
pub fn scan<'a>(
    options: &[u8],
    index: usize,
    cursor: Cursor,
    mut argument: impl FnMut(usize) -> Option<&'a [u8]>,
) -> Step<'a> {
    let end = |index| Step { index, cursor: Cursor::Finished, outcome: Outcome::End };
    if cursor == Cursor::Finished {
        return end(index);
    }
    let Some(word) = argument(index) else { return end(index); };
    if word == b"--" {
        return end(index + 1);
    }
    let offset = match cursor {
        Cursor::Within(offset) => offset,
        _ => 1,
    };
    if !word.starts_with(b"-") || offset >= word.len() {
        return end(index);
    }
    let option = word[offset];
    let suffix = &word[offset + 1..];
    let definition = options.iter().position(|&character| character == option && character.is_ascii_alphanumeric());
    if definition.is_some_and(|position| options.get(position + 1) == Some(&b':')) {
        let (index, outcome) = if !suffix.is_empty() {
            (index + 1, Outcome::Found(option, Some(suffix)))
        } else if let Some(value) = argument(index + 1) {
            (index + 2, Outcome::Found(option, Some(value)))
        } else {
            (index + 1, Outcome::Missing(option))
        };
        return Step { index, cursor: Cursor::Next, outcome };
    }

    let (index, cursor) = if suffix.is_empty() {
        (index + 1, Cursor::Next)
    } else {
        (index, Cursor::Within(offset + 1))
    };
    let outcome = if definition.is_some() { Outcome::Found(option, None) } else { Outcome::Unknown(option) };
    Step { index, cursor, outcome }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suboption_stops_at_the_first_comma_and_marks_only_the_first_equals() {
        let field = suboption(|index| b"key==value,"[index]);
        assert_eq!((field.end, field.equals, field.has_next), (10, Some(3), true));
        let field = suboption(|index| b"flag\0"[index]);
        assert_eq!((field.end, field.equals, field.has_next), (4, None, false));
    }

    #[test]
    fn scans_a_group_followed_by_options_with_arguments() {
        let args = [b"-abtext".as_slice(), b"-b", b"--", b"-a"];
        let argument = |i: usize| args.get(i - 1).copied();
        let first = scan(b"ab:", 1, Cursor::Next, argument);
        assert_eq!(first, Step { index: 1, cursor: Cursor::Within(2), outcome: Outcome::Found(b'a', None) });
        let second = scan(b"ab:", first.index, first.cursor, argument);
        assert_eq!(second, Step { index: 2, cursor: Cursor::Next, outcome: Outcome::Found(b'b', Some(b"text")) });
        assert_eq!(scan(b"ab:", second.index, second.cursor, argument),
            Step { index: 4, cursor: Cursor::Next, outcome: Outcome::Found(b'b', Some(b"--")) });
    }

    #[test]
    fn stops_at_operands_and_tracks_missing_or_unknown_options() {
        let args = [b"-xa".as_slice(), b"--", b"-b"];
        let argument = |i: usize| args.get(i - 1).copied();
        assert_eq!(scan(b"a:", 1, Cursor::Next, argument).outcome, Outcome::Unknown(b'x'));
        assert_eq!(scan(b"a:", 2, Cursor::Next, argument),
            Step { index: 3, cursor: Cursor::Finished, outcome: Outcome::End });
        assert_eq!(scan(b"b", 3, Cursor::Finished, argument).outcome, Outcome::End);
        assert_eq!(scan(b"a:", 1, Cursor::Next, |i| (i == 1).then_some(b"-a")).outcome, Outcome::Missing(b'a'));
        assert_eq!(scan(b"a:", 1, Cursor::Next, |_| Some(b"-")).index, 1);
    }
}
