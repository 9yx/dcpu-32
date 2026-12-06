//! Parse SCCS modification requests and invoke an optional guest validator.
use alloc::vec::Vec;
use dcpu32_programs::startup::Startup;
use dcpu32_user::{EINTR, execvp_iter, exit, fork, waitpid};

use super::{history::MrPolicy, Error};

pub(super) const VALIDATION_FAILED: Error = b"SCCS modification-request validation failed";

pub(super) fn validate(
    start: &Startup<'_>, working: &[u8], policy: MrPolicy<'_>, list: Option<&[u8]>,
) -> Result<Vec<Vec<u8>>, Error> {
    if [policy.validator.unwrap_or_default(), policy.kind].iter()
        .any(|field| field.iter().any(|&byte| matches!(byte, 0 | b'\r' | b'\n')))
    {
        return Err(b"invalid SCCS modification-request flag or module type");
    }
    let Some(program) = policy.validator else {
        return if list.is_none() { Ok(Vec::new()) } else { Err(b"SCCS history has no modification-request flag") };
    };
    let requests = parse(list.ok_or(b"SCCS modification-request list is required".as_slice())?)?;
    if program.is_empty() { return Ok(requests); }
    let mut argv = Vec::from([program, working, policy.kind]);
    argv.extend(requests.iter().map(Vec::as_slice));
    let environment: Vec<_> = start.environment().collect();
    let path = start.environment_value(c"PATH").map(|value| value.to_bytes());
    let child = match fork() {
        Ok(0) => {
            let _ = execvp_iter(program, path, argv.iter().copied(), environment.iter().copied());
            exit(127);
        }
        Ok(child) => child,
        Err(_) => return Err(b"cannot start SCCS modification-request validator"),
    };
    loop {
        match waitpid(child, 0) {
            Ok((_, 0)) => return Ok(requests),
            Ok(_) => return Err(VALIDATION_FAILED),
            Err(EINTR) => (),
            Err(_) => return Err(b"cannot wait for SCCS modification-request validator"),
        }
    }
}

fn parse(mut list: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let mut requests = Vec::new();
    let mut word = Vec::new();
    while let Some((&byte, rest)) = list.split_first() {
        list = rest;
        match byte {
            b'\n' => break,
            b'\\' if list.starts_with(b"\n") => {
                if !word.is_empty() { requests.push(core::mem::take(&mut word)); }
                list = &list[1..];
            }
            b' ' | b'\t' => {
                if !word.is_empty() { requests.push(core::mem::take(&mut word)); }
            }
            0..=31 | 127 => return Err(b"invalid SCCS modification-request list"),
            _ => word.push(byte),
        }
    }
    if !word.is_empty() { requests.push(word); }
    Ok(requests)
}
