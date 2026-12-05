//! Resolve named locale sources before compiling the requested category.

use alloc::collections::BTreeSet;
use dcpu32_user::{
    ENOENT, ENOTDIR, encoding::conversion::LocaleCodeset,
    ffi::{installed_locale_record, write_builtin_locale_category}, locale_data::RECORD_MAX,
};

use super::{charmap_file::Symbols, failure::Failure, source::{self, Definition}, source_file};

pub(super) fn resolve(
    category: &[u8], mut definition: Definition, symbols: Option<&Symbols>, codeset: LocaleCodeset,
    source_path: &[u8], installed_path: &[u8], warn: &mut dyn FnMut(&'static [u8]),
) -> Result<Definition, Failure> {
    let mut visited = BTreeSet::new();
    while let Definition::Copy(name) = definition {
        if visited.contains(&name) {
            return Err(Failure::Invalid(b"cycle in copied locale sources"));
        }
        let text = source_file::find(&name, source_path, source_file::Kind::Locale)
            .map_err(|error| Failure::from_io(error, b"cannot read copied locale source"))?;
        let Some(text) = text else {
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
