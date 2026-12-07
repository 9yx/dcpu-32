//! POSIX alias and unalias built-ins.
use super::{write_declaration, Aliases, Error};
use crate::io::diagnostic;

pub(super) fn define<'a>(aliases: &mut Aliases, args: impl Iterator<Item = &'a [u8]>) -> u8 {
    let mut args = args.peekable();
    args.next_if_eq(&b"--".as_slice());
    if args.peek().is_none() {
        for (name, value) in aliases.entries() {
            if write_declaration(b"", name, Some(value)).is_err() {
                return failure(b"alias", name, b"cannot write alias");
            }
        }
        return 0;
    }
    let mut status = 0;
    for operand in args {
        if let Some(equal) = operand.iter().position(|&byte| byte == b'=') {
            let name = &operand[..equal];
            if let Err(error) = aliases.define(name, &operand[equal + 1..]) {
                let message: &[u8] = if error == Error::BadValue { b"invalid alias name" } else { b"cannot store alias" };
                status = failure(b"alias", name, message);
            }
        } else if let Some(value) = aliases.value(operand) {
            if write_declaration(b"", operand, Some(value)).is_err() {
                return failure(b"alias", operand, b"cannot write alias");
            }
        } else {
            status = failure(b"alias", operand, b"alias not found");
        }
    }
    status
}

pub(super) fn remove<'a>(aliases: &mut Aliases, args: impl Iterator<Item = &'a [u8]>) -> u8 {
    let mut args = args.peekable();
    if args.next_if_eq(&b"-a".as_slice()).is_some() {
        if args.next().is_some() {
            return failure(b"unalias", b"-a", b"unexpected operand");
        }
        aliases.clear();
        return 0;
    }
    args.next_if_eq(&b"--".as_slice());
    if args.peek().is_none() {
        return failure(b"unalias", b"", b"expected an alias name or -a");
    }
    let mut status = 0;
    for name in args {
        if !aliases.remove(name) {
            status = failure(b"unalias", name, b"alias not found");
        }
    }
    status
}

fn failure(utility: &[u8], name: &[u8], message: &[u8]) -> u8 {
    diagnostic(utility, name, message);
    1
}
