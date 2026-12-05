//! Resolve locale and character-map input files.

use alloc::vec::Vec;
use dcpu32_programs::io::input;
use dcpu32_user::{ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX};

use super::read_source;

pub(super) enum Kind { Locale, Charmap }

pub(super) fn read(name: &[u8], search: &[u8], kind: Kind) -> Result<Vec<u8>, u32> {
    match input(name, read_source) {
        Err(ENOENT) if name != b"-" && !name.is_empty() && !name.contains(&b'/') => {
            find(name, search, kind)?.ok_or(ENOENT)
        }
        result => result,
    }
}

pub(super) fn find(name: &[u8], search: &[u8], kind: Kind) -> Result<Option<Vec<u8>>, u32> {
    let (subdirectory, system) = match kind {
        Kind::Locale => (b"/locales/".as_slice(), b"/usr/share/i18n/locales".as_slice()),
        Kind::Charmap => (b"/charmaps/".as_slice(), b"/usr/share/i18n/charmaps".as_slice()),
    };
    let directories = search.split(|&byte| byte == b':').filter(|root| !root.is_empty())
        .flat_map(|root| [(root, subdirectory), (root, b"/".as_slice())])
        .chain(core::iter::once((system, b"/".as_slice())));
    let mut path = Vec::new();
    for (root, separator) in directories {
        if root.len() + separator.len() + name.len() >= PATH_MAX {
            return Err(ENAMETOOLONG);
        }
        path.clear();
        path.extend_from_slice(root);
        path.extend_from_slice(separator);
        path.extend_from_slice(name);
        match input(&path, read_source) {
            Ok(data) => return Ok(Some(data)),
            Err(ENOENT | ENOTDIR) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}
