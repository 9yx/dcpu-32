#![no_std]
#![no_main]

extern crate alloc;

#[cfg(target_arch = "dcpu32")]
#[path = "newgrp/password.rs"]
mod password;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    accounts::{numeric_gid, Passwd, TrustedAccounts},
    chdir, execve, getegid, getgroups, getresuid, setgid, setgroups, setresuid,
    EINVAL, ENOENT, ENOSPC, EPERM, NGROUPS_MAX,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut login = false;
    while let Some(option) = args.next_if(|arg| arg.starts_with(b"-")) {
        match option {
            b"--" => break,
            b"-l" | b"-" => login = true,
            _ => return usage(),
        }
    }
    let group = args.next();
    if args.next().is_some() {
        return usage();
    }
    let Ok([uid, _, _]) = getresuid() else { return identity_error(); };

    let mut account_record = [0; 4096];
    let database = TrustedAccounts::open();
    let account = database.as_ref().map_err(|error| *error)
        .and_then(|db| db.user(uid, &mut account_record));
    let change = database.as_ref().map_err(|error| *error).and_then(|db| {
        let account = account.as_ref().map_err(|error| *error)?.as_ref();
        change_group(db, uid, account, group)
    });
    if let Err(error) = change {
        let message = match error {
            ENOENT => b"unknown user or group".as_slice(),
            EPERM => b"not authorized to change group",
            ENOSPC => b"too many supplementary groups",
            _ => b"cannot change group",
        };
        diagnostic(b"newgrp", group.unwrap_or_default(), message);
    }
    drop(database);

    // Drop the saved UID as well, before touching shell startup files.
    if setresuid(uid, uid, uid).is_err() || getresuid() != Ok([uid; 3]) {
        return identity_error();
    }
    launch(start, account.ok().flatten().as_ref(), login)
}

fn change_group(
    db: &TrustedAccounts, uid: u32, account: Option<&Passwd<'_>>, operand: Option<&[u8]>,
) -> Result<(), u32> {
    let old = getegid()?;
    let mut previous = [0; NGROUPS_MAX];
    let previous_count = getgroups(&mut previous)?;
    let previous = &previous[..previous_count];
    let mut groups = [0; NGROUPS_MAX];
    let (gid, count) = if let Some(name) = operand {
        let mut record = [0; 4096];
        let group = db.group(name, &mut record)?;
        let gid = group.as_ref().map(|record| record.gid).or_else(|| numeric_gid(name)).ok_or(ENOENT)?;
        let listed = account.zip(group.as_ref())
            .is_some_and(|(user, group)| group.members().any(|member| member == user.name));
        if uid != 0 && !listed && !account.is_some_and(|user| user.gid == gid) && !previous.contains(&gid) && old != gid {
            // The USB monitor cannot collect a password on a private TTY.
            #[cfg(target_arch = "aarch64")]
            return Err(EPERM);
            #[cfg(target_arch = "dcpu32")]
            password::authorize(group.as_ref().ok_or(EPERM)?.password)?;
        }
        let count = supplementary(previous, old, gid, &mut groups);
        (gid, count)
    } else {
        let user = account.ok_or(ENOENT)?;
        let mut count = 0;
        db.for_each_group(user.name.to_bytes(), |gid| {
            if !groups[..count].contains(&gid) {
                *groups.get_mut(count).ok_or(ENOSPC)? = gid;
                count += 1;
            }
            Ok(())
        })?;
        (user.gid, count)
    };
    if gid == u32::MAX {
        return Err(EINVAL);
    }
    let current = &groups[..count];
    if previous != current {
        setgroups(current)?;
    }
    if let Err(error) = setgid(gid) {
        if previous != current && setgroups(previous).is_err() {
            dcpu32_user::exit(identity_error());
        }
        return Err(error);
    }
    Ok(())
}

fn supplementary(previous: &[u32], old: u32, new: u32, groups: &mut [u32; NGROUPS_MAX]) -> usize {
    let old_listed = previous.contains(&old);
    let mut count = 0;
    for &gid in previous {
        if old_listed || gid != new || old == new {
            groups[count] = gid;
            count += 1;
        }
    }
    let add = if old_listed { new } else { old };
    if old != new && count < groups.len() && !groups[..count].contains(&add) {
        groups[count] = add;
        count += 1;
    }
    count
}

fn launch(start: &Startup<'_>, account: Option<&Passwd<'_>>, login: bool) -> i32 {
    let shell = account.map(|user| user.shell.to_bytes()).filter(|path| path.starts_with(b"/"))
        .unwrap_or(b"/bin/sh");
    let name = shell.rsplit(|&byte| byte == b'/').next().unwrap_or(b"sh");
    if login {
        let home = account.map(|user| user.home.to_bytes()).filter(|path| path.starts_with(b"/"))
            .unwrap_or(b"/");
        let home = if chdir(home).is_ok() { home } else {
            diagnostic(b"newgrp", home, b"cannot enter home directory");
            if chdir(b"/").is_err() {
                return 1;
            }
            b"/"
        };
        let user = account.map_or(b"".as_slice(), |user| user.name.to_bytes());
        let home = joined(b"HOME=", home);
        let shell_env = joined(b"SHELL=", shell);
        let user_env = joined(b"USER=", user);
        let login_env = joined(b"LOGNAME=", user);
        let argv0 = joined(b"-", name);
        let mut env: Vec<&[u8]> = Vec::from([
            b"PATH=/bin:/usr/bin".as_slice(), &home, &shell_env, &user_env, &login_env,
        ]);
        if let Some(term) = start.environment().find(|value| value.starts_with(b"TERM=")) {
            env.push(term);
        }
        let _ = execve(shell, &[&argv0], &env);
    } else {
        let env: Vec<&[u8]> = start.environment().collect();
        let _ = execve(shell, &[name], &env);
    }
    diagnostic(b"newgrp", shell, b"cannot start shell");
    126
}

fn joined(prefix: &[u8], value: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(prefix.len() + value.len());
    bytes.extend_from_slice(prefix);
    bytes.extend_from_slice(value);
    bytes
}

fn usage() -> i32 {
    diagnostic(b"newgrp", b"", b"usage: newgrp [-l] [group]");
    2
}

fn identity_error() -> i32 {
    diagnostic(b"newgrp", b"", b"cannot establish process credentials");
    1
}
