//! Shell policy for POSIX getopts.
use dcpu32_user::options::{scan, Outcome};

use super::parameters::Values;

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
    let step = scan(options, index.min(args.len() + 1), view.option_cursor(), |i| args.get(i - 1));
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
