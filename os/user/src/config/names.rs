//! Names used by getconf, backed by the public C headers.
include!(concat!(env!("OUT_DIR"), "/configuration_names.rs"));

fn find(names: &[(&[u8], i32)], name: &[u8]) -> Option<i32> {
    names.iter().find(|(key, _)| *key == name).map(|(_, value)| *value)
}

fn posix_suffix(name: &[u8]) -> &[u8] {
    if let Some(suffix) = name.strip_prefix(b"_POSIX_") {
        suffix
    } else if name.starts_with(b"_POSIX2_") {
        &name[b"_POSIX".len()..]
    } else if name.starts_with(b"POSIX2_") {
        &name[b"POSIX".len()..]
    } else {
        name
    }
}

pub fn sysconf_selector(name: &[u8]) -> Option<i32> {
    let name = posix_suffix(name.strip_prefix(b"_SC_").unwrap_or(name));
    let name = match name {
        b"PAGE_SIZE" => b"PAGESIZE",
        option if option.starts_with(b"_XOPEN_") => &option[1..],
        option => option,
    };
    find(SYSTEM_NAMES, name)
}

pub fn pathconf_selector(name: &[u8]) -> Option<i32> {
    let name = posix_suffix(name.strip_prefix(b"_PC_").unwrap_or(name));
    find(PATH_NAMES, name.strip_prefix(b"POSIX_").unwrap_or(name))
}

pub fn confstr_selector(name: &[u8]) -> Option<i32> {
    find(STRING_NAMES, name.strip_prefix(b"_CS_").unwrap_or(name))
}

pub fn limit_constant(name: &[u8]) -> Option<i32> {
    if name.starts_with(b"POSIX2_") {
        LIMIT_NAMES.iter().find(|(key, _)| key.strip_prefix(b"_") == Some(name)).map(|(_, value)| *value)
    } else {
        find(LIMIT_NAMES, name)
    }
}
