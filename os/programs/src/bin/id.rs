#![no_std]
#![no_main]
extern crate alloc;

use alloc::vec::Vec;
use dcpu32_programs::{accounts, io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    allocator::Allocator, ffi::{iswprint, mbrtowc, select_environment_ctype, MbState},
    getegid, geteuid, getgid, getgroups, getuid, ENOENT, ENOMEM, NGROUPS_MAX,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Full,
    User,
    Group,
    Groups,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Number,
    Name,
    Both,
}

struct Identity {
    uid: u32,
    gid: u32,
    euid: u32,
    egid: u32,
    groups: Vec<u32>,
}

impl Identity {
    fn read(user: Option<&[u8]>, want_groups: bool) -> Result<Self, u32> {
        let mut groups = Vec::new();
        if let Some(login) = user {
            let (uid, gid) = accounts::user_ids(login).ok_or(ENOENT)?;
            if want_groups {
                accounts::for_each_group(login, |id| {
                    if !groups.contains(&id) {
                        groups.try_reserve(1).map_err(|_| ENOMEM)?;
                        groups.push(id);
                    }
                    Ok(())
                })?;
            }
            return Ok(Self { uid, gid, euid: uid, egid: gid, groups });
        }
        if want_groups {
            let mut affiliations = [0; NGROUPS_MAX];
            let count = getgroups(&mut affiliations)?;
            groups.try_reserve_exact(count).map_err(|_| ENOMEM)?;
            groups.extend_from_slice(&affiliations[..count]);
        }
        Ok(Self { uid: getuid()?, gid: getgid()?, euid: geteuid()?, egid: getegid()?, groups })
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut mode = Mode::Full;
    let mut real = false;
    let mut names = false;
    let user = loop {
        match args.next() {
            Some(b"--") => break args.next(),
            Some(option) if option.len() > 1 && option[0] == b'-' => {
                for &flag in &option[1..] {
                    let next = match flag {
                        b'u' => Mode::User,
                        b'g' => Mode::Group,
                        b'G' => Mode::Groups,
                        b'n' => { names = true; continue; }
                        b'r' => { real = true; continue; }
                        _ => return usage(),
                    };
                    if mode != Mode::Full && next != mode {
                        return usage();
                    }
                    mode = next;
                }
            }
            operand => break operand,
        }
    };
    if args.next().is_some() || (mode == Mode::Full && (names || real)) || (mode == Mode::Groups && real) {
        return usage();
    }
    let identity = match Identity::read(user, matches!(mode, Mode::Full | Mode::Groups)) {
        Ok(identity) => identity,
        Err(error) => {
            diagnostic(b"id", user.unwrap_or(b""), if error == ENOENT { b"unknown user" } else { b"cannot read identity" });
            return 1;
        }
    };
    let style = if names { Style::Name } else { Style::Number };
    if mode == Mode::Full || names {
        let _ = unsafe { select_environment_ctype() };
    }
    if output(&identity, mode, style, real, user).and_then(|()| write_all(1, b"\n")).is_err() {
        diagnostic(b"id", b"", b"cannot write identity");
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(b"id", b"", b"usage: id [user] | id -G [-n] [user] | id -g|-u [-nr] [user]");
    2
}

fn output(identity: &Identity, mode: Mode, style: Style, real: bool, login: Option<&[u8]>) -> Result<(), u32> {
    let Identity { uid, gid, euid, egid, ref groups } = *identity;
    match mode {
        Mode::User => user_id(if real { uid } else { euid }, style, login)?,
        Mode::Group => group_id(if real { gid } else { egid }, style)?,
        Mode::Groups => {
            group_id(egid, style)?;
            if gid != egid {
                write_all(1, b" ")?;
                group_id(gid, style)?;
            }
            for (index, &group) in groups.iter().enumerate() {
                if group != gid && group != egid && !groups[..index].contains(&group) {
                    write_all(1, b" ")?;
                    group_id(group, style)?;
                }
            }
        }
        Mode::Full => {
            write_all(1, b"uid=")?;
            user_id(uid, Style::Both, login)?;
            write_all(1, b" gid=")?;
            group_id(gid, Style::Both)?;
            if euid != uid {
                write_all(1, b" euid=")?;
                user_id(euid, Style::Both, None)?;
            }
            if egid != gid {
                write_all(1, b" egid=")?;
                group_id(egid, Style::Both)?;
            }
            let mut separator = b" groups=".as_slice();
            for (index, &group) in groups.iter().enumerate() {
                if (login.is_none() || group != gid) && !groups[..index].contains(&group) {
                    write_all(1, separator)?;
                    group_id(group, Style::Both)?;
                    separator = b",";
                }
            }
        }
    }
    Ok(())
}

fn user_id(id: u32, style: Style, login: Option<&[u8]>) -> Result<(), u32> {
    let mut buffer = [0; 255];
    let name = login.or_else(|| {
        let length = if style != Style::Number { accounts::user_name(id, &mut buffer)? } else { return None; };
        Some(&buffer[..length])
    });
    print_id(id, style, name)
}

fn group_id(id: u32, style: Style) -> Result<(), u32> {
    let mut buffer = [0; 255];
    let length = if style != Style::Number { accounts::group_name(id, &mut buffer) } else { None };
    print_id(id, style, length.map(|length| &buffer[..length]))
}

fn print_id(id: u32, style: Style, name: Option<&[u8]>) -> Result<(), u32> {
    let name = name.filter(|name| printable(name));
    if style == Style::Name {
        if let Some(name) = name {
            return write_all(1, name);
        }
    }
    write_all(1, number(id.into(), &mut [0; 20]))?;
    if style == Style::Both {
        if let Some(name) = name {
            write_all(1, b"(")?;
            write_all(1, name)?;
            write_all(1, b")")?;
        }
    }
    Ok(())
}

fn printable(mut name: &[u8]) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut state = MbState::default();
    while !name.is_empty() {
        let mut character = 0;
        let width = unsafe { mbrtowc(&mut character, name.as_ptr().cast(), name.len(), &mut state) };
        if width == 0 || width > name.len() || iswprint(character as u32) == 0 {
            return false;
        }
        name = &name[width..];
    }
    true
}
