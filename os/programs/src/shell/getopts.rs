//! Scan POSIX short options without changing the argument list.
use super::{parameters::Values, variables::OptionCursor};

#[derive(Debug, PartialEq, Eq)]
enum Outcome<'a> {
    Found(u8, Option<&'a [u8]>),
    Unknown(u8),
    Missing(u8),
    End,
}

#[derive(Debug, PartialEq, Eq)]
struct Step<'a> {
    index: usize,
    cursor: OptionCursor,
    outcome: Outcome<'a>,
}

fn scan<'a>(options: &[u8], args: Values<'a>, index: usize, cursor: OptionCursor) -> Step<'a> {
    let end = |index| Step { index, cursor: OptionCursor::Finished, outcome: Outcome::End };
    if cursor == OptionCursor::Finished {
        return end(index);
    }
    let Some(word) = args.get(index - 1) else { return end(args.len() + 1); };
    if word == b"--" {
        return end(index + 1);
    }
    let offset = match cursor {
        OptionCursor::Within(offset) => offset,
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
        } else if let Some(argument) = args.get(index) {
            (index + 2, Outcome::Found(option, Some(argument)))
        } else {
            (index + 1, Outcome::Missing(option))
        };
        return Step { index, cursor: OptionCursor::Next, outcome };
    }

    let (index, cursor) = if suffix.is_empty() {
        (index + 1, OptionCursor::Next)
    } else {
        (index, OptionCursor::Within(offset + 1))
    };
    let outcome = if definition.is_some() { Outcome::Found(option, None) } else { Outcome::Unknown(option) };
    Step { index, cursor, outcome }
}

#[cfg(target_arch = "dcpu32")]
pub(super) fn run<'a>(
    args: impl Iterator<Item = &'a [u8]>,
    positionals: Values<'_>,
    variables: &mut super::variables::Variables<'_>,
    temporary: Option<&super::variables::Edits>,
    shell_name: &[u8],
) -> u8 {
    use crate::io::diagnostic;
    use super::{parameters::decimal, syntax::MAX_ARGS, variables::valid_name};

    let mut args = args.peekable();
    args.next_if_eq(&b"--".as_slice());
    let (Some(options), Some(name)) = (args.next(), args.next()) else {
        diagnostic(b"getopts", b"", b"usage: getopts optstring name [argument ...]");
        return 2;
    };
    if !valid_name(name) {
        diagnostic(b"getopts", name, b"invalid variable name");
        return 2;
    }
    let mut explicit = [&b""[..]; MAX_ARGS];
    let mut count = 0;
    for argument in args {
        let Some(slot) = explicit.get_mut(count) else {
            diagnostic(b"getopts", b"", b"too many arguments");
            return 2;
        };
        *slot = argument;
        count += 1;
    }
    let args = if count == 0 { positionals } else { Values::Initial(&explicit[..count]) };
    let view = variables.view();
    let view = temporary.map_or(view, |edits| view.with(edits));
    let index = view.value(b"OPTIND").unwrap_or(b"1");
    let Some(index) = core::str::from_utf8(index).ok().and_then(|digits| digits.parse::<usize>().ok())
        .filter(|&index| index != 0)
    else {
        diagnostic(b"getopts", b"OPTIND", b"expected a positive argument index");
        return 2;
    };
    let silent = options.starts_with(b":");
    let step = scan(options, args, index.min(args.len() + 1), view.option_cursor());
    let (option, argument, status) = match &step.outcome {
        Outcome::Found(option, argument) => (*option, *argument, 0),
        Outcome::Unknown(option) if silent => (b'?', Some(core::slice::from_ref(option)), 0),
        Outcome::Missing(option) if silent => (b':', Some(core::slice::from_ref(option)), 0),
        Outcome::Unknown(_) | Outcome::Missing(_) => (b'?', None, 0),
        Outcome::End => (b'?', None, 1),
    };
    let mut digits = [0; 10];
    let index = decimal(step.index as u32, &mut digits);
    if let Err((name, error)) = variables.set_options(name, &[option], argument, index, step.cursor) {
        diagnostic(b"getopts", name, error.message());
        return 2;
    }
    if !silent {
        match step.outcome {
            Outcome::Unknown(option) => diagnostic(shell_name, &[option], b"illegal option"),
            Outcome::Missing(option) => diagnostic(shell_name, &[option], b"option requires an argument"),
            _ => (),
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_a_group_followed_by_options_with_arguments() {
        let args = Values::Initial(&[b"-abtext", b"-b", b"--", b"-a"]);
        let first = scan(b"ab:", args, 1, OptionCursor::Next);
        assert_eq!(first, Step { index: 1, cursor: OptionCursor::Within(2), outcome: Outcome::Found(b'a', None) });
        let second = scan(b"ab:", args, first.index, first.cursor);
        assert_eq!(second, Step { index: 2, cursor: OptionCursor::Next, outcome: Outcome::Found(b'b', Some(b"text")) });
        assert_eq!(scan(b"ab:", args, second.index, second.cursor),
            Step { index: 4, cursor: OptionCursor::Next, outcome: Outcome::Found(b'b', Some(b"--")) });
    }

    #[test]
    fn stops_at_operands_and_tracks_missing_or_unknown_options() {
        let args = Values::Initial(&[b"-xa", b"--", b"-b"]);
        assert_eq!(scan(b"a:", args, 1, OptionCursor::Next).outcome, Outcome::Unknown(b'x'));
        assert_eq!(scan(b"a:", args, 2, OptionCursor::Next),
            Step { index: 3, cursor: OptionCursor::Finished, outcome: Outcome::End });
        assert_eq!(scan(b"b", args, 3, OptionCursor::Finished).outcome, Outcome::End);
        assert_eq!(scan(b"a:", Values::Initial(&[b"-a"]), 1, OptionCursor::Next).outcome, Outcome::Missing(b'a'));
        assert_eq!(scan(b"a:", Values::Initial(&[b"-", b"-a"]), 1, OptionCursor::Next).index, 1);
    }
}
