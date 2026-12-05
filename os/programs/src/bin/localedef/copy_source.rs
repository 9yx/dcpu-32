//! Resolve named locale sources before compiling the requested category.

use alloc::{collections::BTreeSet, vec::Vec};
use dcpu32_programs::io::input;
use dcpu32_user::{
    ENOENT, ENOTDIR, PATH_MAX, encoding::conversion::LocaleCodeset,
    ffi::{installed_locale_record, write_builtin_locale_category}, locale_data::RECORD_MAX,
};

use super::{charmap_file::Symbols, failure::Failure, read_source, source::{self, Definition}};

pub(super) fn resolve(
    category: &[u8], mut definition: Definition, symbols: Option<&Symbols>, codeset: LocaleCodeset,
    source_path: &[u8], installed_path: &[u8], warn: &mut dyn FnMut(&'static [u8]),
) -> Result<Definition, Failure> {
    let mut visited = BTreeSet::new();
    while let Definition::Copy(name) = definition {
        if visited.contains(&name) {
            return Err(Failure::Invalid(b"cycle in copied locale sources"));
        }
        let Some(text) = load(&name, source_path)? else {
            return match installed_locale_record(&name, category, installed_path) {
                Ok(Some(record)) => Ok(Definition::Compiled { bytes: record.bytes.into(), codeset: record.codeset }),
                Ok(None) => {
                    let mut builtin = [0; RECORD_MAX];
                    let (record, codeset) = write_builtin_locale_category(&name, category, &mut builtin)
                        .map_err(|error| Failure::from_io(error, b"cannot encode built-in locale category"))?
                        .ok_or(b"copied locale source or category not found".as_slice())?;
                    Ok(Definition::Compiled { bytes: record.to_vec().into(), codeset: Some(codeset) })
                }
                Err(ENOENT | ENOTDIR) => Err(Failure::Invalid(b"copied locale category lacks encoding information")),
                Err(error) => Err(Failure::from_io(error, b"invalid or incompatible copied locale record")),
            };
        };
        visited.insert(name);
        let mut definitions = source::parse(&text, symbols, codeset, Some(category), warn)?;
        definition = definitions.pop().ok_or(b"copied locale lacks the requested category".as_slice())?.1;
    }
    Ok(definition)
}

fn load(name: &[u8], search: &[u8]) -> Result<Option<Vec<u8>>, Failure> {
    let directories = search.split(|&byte| byte == b':').filter(|root| !root.is_empty())
        .flat_map(|root| [(root, b"/locales/".as_slice()), (root, b"/".as_slice())])
        .chain(core::iter::once((b"/usr/share/i18n/locales".as_slice(), b"/".as_slice())));
    let mut path = Vec::new();
    for (root, separator) in directories {
        if root.len() >= PATH_MAX - separator.len() - name.len() {
            return Err(Failure::Limit(b"copied locale source path too long"));
        }
        path.clear();
        path.extend_from_slice(root);
        path.extend_from_slice(separator);
        path.extend_from_slice(name);
        match input(&path, read_source) {
            Ok(data) => return Ok(Some(data)),
            Err(ENOENT | ENOTDIR) => continue,
            Err(error) => return Err(Failure::from_io(error, b"cannot read copied locale source")),
        }
    }
    Ok(None)
}
