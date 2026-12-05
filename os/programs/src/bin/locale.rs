#![no_std]
#![no_main]

extern crate alloc;

#[path = "locale/keywords.rs"]
mod keywords;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use alloc::{collections::BTreeSet, vec::Vec};
use core::ffi::{CStr, c_char};
use dcpu32_programs::{io::{diagnostic, number}, startup::Startup};
use dcpu32_user::{
    EINTR, ENOENT, O_CLOEXEC, O_DIRECTORY, O_RDONLY, close, fstatat, open, read_dir,
    dirent::{DT_LNK, DT_REG, DT_UNKNOWN, DirEntry},
    ffi::{active_charmap_name, builtin_charmap_names, builtin_locale_names, locale_name_from_environment,
        visit_installed_locale_names, localeconv, setlocale, Lconv},
    locale_data::valid_name,
    stat::{S_IFMT, S_IFREG},
};
use keywords::{CATEGORIES, Category, Keyword, Kind, langinfo};
use lines::BufferedOutput;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"locale";
const CHARMAP_DIRECTORY: &[u8] = b"/usr/share/i18n/charmaps";

#[derive(Clone, Copy, Default)]
struct Selection {
    category: bool,
    keywords: u32,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut list_locales = false;
    let mut list_charmaps = false;
    let mut show_categories = false;
    let mut show_keywords = false;
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        for &flag in &word[1..] {
            match flag {
                b'a' => list_locales = true,
                b'm' => list_charmaps = true,
                b'c' => show_categories = true,
                b'k' => show_keywords = true,
                _ => return usage(),
            }
        }
    }

    let mut output = BufferedOutput::new(1);
    let environment = Environment {
        start,
        all: start.environment_value(c"LC_ALL").map(CStr::to_bytes),
        lang: start.environment_value(c"LANG").map(CStr::to_bytes),
    };
    let mut status = 0;
    let result = if list_locales || list_charmaps {
        if list_locales && list_charmaps || show_categories || show_keywords || args.next().is_some() {
            return usage();
        }
        if list_locales {
            let search = start.environment_value(c"LOCPATH").map(CStr::to_bytes).unwrap_or_default();
            let mut names: BTreeSet<_> = builtin_locale_names().map(|name| name.to_bytes().to_vec()).collect();
            if visit_installed_locale_names(search, |name| {
                if !names.contains(name) {
                    names.insert(name.to_vec());
                }
            }).is_err() {
                diagnostic(NAME, b"", b"cannot list installed locales");
                return 1;
            }
            write_names(names.iter().map(|name| name.as_slice()), &mut output)
        } else {
            let files = match charmap_files() {
                Ok(files) => files,
                Err(_) => {
                    diagnostic(NAME, CHARMAP_DIRECTORY, b"cannot list installed charmaps");
                    return 1;
                }
            };
            write_names(builtin_charmap_names().map(CStr::to_bytes), &mut output)
                .and_then(|()| write_names(files.iter().map(Vec::as_slice), &mut output))
        }
    } else if args.peek().is_none() {
        if show_categories || show_keywords { return usage(); }
        environment.write(&mut output)
    } else {
        let selections = select(args, &mut status);
        query(&environment, &selections, show_categories, show_keywords, &mut status, &mut output)
    };

    if result.and_then(|()| output.flush()).is_err() {
        diagnostic(NAME, b"", b"cannot write stdout");
        return 1;
    }
    status
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: locale [-a|-m] | locale [-ck] name ...");
    2
}

fn write_names<'a>(names: impl Iterator<Item = &'a [u8]>, output: &mut BufferedOutput) -> Result<(), u32> {
    for name in names {
        output.append(name)?;
        output.append(b"\n")?;
    }
    Ok(())
}

fn charmap_files() -> Result<BTreeSet<Vec<u8>>, u32> {
    let fd = match open(CHARMAP_DIRECTORY, O_RDONLY | O_DIRECTORY | O_CLOEXEC) {
        Err(ENOENT) => return Ok(BTreeSet::new()),
        result => result?,
    };
    let result = collect_charmap_files(fd);
    let closed = close(fd);
    result.and_then(|files| closed.map(|()| files))
}

fn collect_charmap_files(fd: i32) -> Result<BTreeSet<Vec<u8>>, u32> {
    let mut files = BTreeSet::new();
    let mut entries = [DirEntry::EMPTY; 4];
    loop {
        let count = match read_dir(fd, &mut entries, 0) {
            Err(EINTR) => continue,
            result => result?,
        };
        if count == 0 { return Ok(files); }
        for entry in &entries[..count] {
            let name = entry.name();
            if !valid_name(name) { continue; }
            let regular = match entry.d_type {
                DT_REG => true,
                DT_LNK | DT_UNKNOWN => match fstatat(fd, name, 0) {
                    Ok(stat) => stat.st_mode & S_IFMT == S_IFREG,
                    Err(ENOENT) => false,
                    Err(error) => return Err(error),
                },
                _ => false,
            };
            if regular {
                let mut path = CHARMAP_DIRECTORY.to_vec();
                path.push(b'/');
                path.extend_from_slice(name);
                files.insert(path);
            }
        }
    }
}

struct Environment<'a, 'b> {
    start: &'b Startup<'a>,
    all: Option<&'a [u8]>,
    lang: Option<&'a [u8]>,
}

impl<'a> Environment<'a, '_> {
    fn effective(&self, category: &Category) -> &'a CStr {
        locale_name_from_environment(category.id, |name| self.start.environment_value(name))
            .expect("locale utility category is supported")
    }

    fn write(&self, output: &mut BufferedOutput) -> Result<(), u32> {
        assignment(output, b"LANG", self.lang.unwrap_or_default(), false)?;
        let overridden = self.all.is_some_and(|value| !value.is_empty());
        for category in CATEGORIES {
            let explicit = self.start.environment().find_map(|entry| {
                entry.strip_prefix(category.name)?.strip_prefix(b"=")
            });
            if let Some(value) = explicit.filter(|_| !overridden) {
                assignment(output, category.name, value, false)?;
            } else {
                let name = self.effective(category);
                let name = if activate(category, name) { name.to_bytes() } else { b"C" };
                assignment(output, category.name, name, true)?;
            }
        }
        assignment(output, b"LC_ALL", self.all.unwrap_or_default(), false)
    }
}

fn activate(category: &Category, name: &CStr) -> bool {
    !unsafe { setlocale(category.id, name.as_ptr()) }.is_null()
}

fn assignment(output: &mut BufferedOutput, name: &[u8], value: &[u8], implied: bool) -> Result<(), u32> {
    output.append(name)?;
    output.append(b"=")?;
    if implied {
        // setlocale accepts only POSIX names and portable catalog names.
        output.append(b"\"")?;
        output.append(value)?;
        output.append(b"\"")?;
    } else if value.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_.@-".contains(byte)) {
        output.append(value)?;
    } else {
        output.append(b"'")?;
        for (index, word) in value.split(|&byte| byte == b'\'').enumerate() {
            if index != 0 { output.append(b"'\\''")?; }
            output.append(word)?;
        }
        output.append(b"'")?;
    }
    output.append(b"\n")
}

fn select<'a>(names: impl Iterator<Item = &'a [u8]>, status: &mut i32) -> [Selection; CATEGORIES.len()] {
    let mut selections = [Selection::default(); CATEGORIES.len()];
    for name in names {
        let mut found = false;
        for (category, selection) in CATEGORIES.iter().zip(&mut selections) {
            if name == category.name {
                selection.category = true;
                selection.keywords = (1 << category.keywords.len()) - 1;
                found = true;
            } else if let Some(index) = category.keywords.iter().position(|keyword| name == keyword.name) {
                selection.category = true;
                selection.keywords |= 1 << index;
                found = true;
            }
        }
        if !found {
            diagnostic(NAME, name, b"unknown category or keyword");
            *status = 1;
        }
    }
    selections
}

fn query(
    environment: &Environment<'_, '_>, selections: &[Selection], show_categories: bool,
    show_keywords: bool, status: &mut i32, output: &mut BufferedOutput,
) -> Result<(), u32> {
    for (category, selection) in CATEGORIES.iter().zip(selections) {
        if !selection.category { continue; }
        let name = environment.effective(category);
        if !activate(category, name) {
            diagnostic(NAME, category.name, b"unsupported locale");
            *status = 1;
            continue;
        }
        if show_categories {
            output.append(category.name)?;
            output.append(b"\n")?;
        }
        // Single-threaded utility, no locale changes during formatting.
        let conventions = unsafe { &*localeconv() };
        for (index, keyword) in category.keywords.iter().enumerate() {
            if selection.keywords & (1 << index) != 0 {
                write_keyword(output, keyword, conventions, show_keywords)?;
            }
        }
    }
    Ok(())
}

fn write_keyword(
    output: &mut BufferedOutput, keyword: &Keyword, conventions: &Lconv, show_name: bool,
) -> Result<(), u32> {
    let numeric = matches!(keyword.kind, Kind::Number(_) | Kind::Grouping(_));
    if show_name {
        output.append(keyword.name)?;
        output.append(if numeric { b"=" } else { b"=\"" })?;
    }
    match keyword.kind {
        Kind::Charmap => text(output, active_charmap_name().to_bytes())?,
        Kind::Text(item) => text(output, langinfo(item))?,
        Kind::TextList(first, count) => text_list(output, (first..first + count).map(langinfo))?,
        Kind::DelimitedText(item) => text_list(output, langinfo(item).split(|&byte| byte == b';'))?,
        Kind::Convention(field) => text(output, convention_text(conventions, field))?,
        Kind::Number(field) => convention_number(output, field(conventions))?,
        Kind::Grouping(field) => {
            let groups = convention_text(conventions, field);
            if groups.is_empty() {
                output.append(b"-1")?;
            } else {
                for (index, &group) in groups.iter().enumerate() {
                    if index != 0 { output.append(b";")?; }
                    convention_number(output, group as c_char)?;
                }
                if groups.last() != Some(&(c_char::MAX as u8)) {
                    output.append(b";0")?;
                }
            }
        }
    }
    if show_name && !numeric { output.append(b"\"")?; }
    output.append(b"\n")
}

fn convention_text(conventions: &Lconv, field: fn(&Lconv) -> *const c_char) -> &[u8] {
    // libc owns the NUL-terminated localeconv strings.
    unsafe { CStr::from_ptr(field(conventions)) }.to_bytes()
}

fn convention_number(output: &mut BufferedOutput, value: c_char) -> Result<(), u32> {
    if value == c_char::MAX {
        output.append(b"-1")
    } else {
        output.append(number(value as u64, &mut [0; 20]))
    }
}

fn text(output: &mut BufferedOutput, value: &[u8]) -> Result<(), u32> {
    for &byte in value {
        match byte {
            b';' | b'\\' | b'"' => output.append(&[b'\\', byte])?,
            0..=31 | 127 => output.append(&[b'\\', b'0' + (byte >> 6), b'0' + ((byte >> 3) & 7), b'0' + (byte & 7)])?,
            _ => output.append(&[byte])?,
        }
    }
    Ok(())
}

fn text_list<'a>(output: &mut BufferedOutput, values: impl Iterator<Item = &'a [u8]>) -> Result<(), u32> {
    for (index, value) in values.enumerate() {
        if index != 0 { output.append(b";")?; }
        text(output, value)?;
    }
    Ok(())
}
