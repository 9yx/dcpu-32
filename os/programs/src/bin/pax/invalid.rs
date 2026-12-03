//! Policy for archive names that the receiving filesystem cannot represent.
use super::{
    NAME,
    archive::{Kind, Member, Reader},
    rename::Naming,
};
use alloc::{string::String, vec::Vec};
use dcpu32_programs::io::diagnostic;
use dcpu32_user::{PATH_MAX, dirent::NAME_MAX};

#[derive(Clone, Copy, Default)]
pub(super) enum Policy {
    #[default]
    Bypass,
    Binary,
    Rename,
    Utf8,
    Write,
}

#[derive(Clone, Copy)]
enum Encoding {
    Native,
    Utf8,
    Unknown,
}

pub(super) enum Outcome {
    Use,
    Skip,
    Reject,
}

impl Policy {
    pub fn parse(value: &[u8]) -> Option<Self> {
        Some(match value {
            b"bypass" => Self::Bypass,
            b"binary" => Self::Binary,
            b"rename" => Self::Rename,
            b"UTF-8" => Self::Utf8,
            b"write" => Self::Write,
            _ => return None,
        })
    }

    pub fn prepare(
        self,
        reader: Option<&Reader<'_>>,
        member: &mut Member,
        max_component: usize,
        max_symlink: usize,
        naming: &mut Naming<'_>,
    ) -> Result<Outcome, u32> {
        let path_encoding = self.encoding(reader, b"path", &member.name);
        let target_encoding = self.encoding(reader, b"linkpath", &member.target);
        let outcome = self.path(
            &mut member.name,
            path_encoding,
            max_component,
            PATH_MAX - 1,
            naming,
            false,
        )?;
        if !matches!(outcome, Outcome::Use) {
            return Ok(outcome);
        }
        match member.kind {
            Kind::Hardlink => self.path(
                &mut member.target,
                target_encoding,
                max_component,
                PATH_MAX - 1,
                naming,
                true,
            ),
            Kind::Symlink => self.path(
                &mut member.target,
                target_encoding,
                usize::MAX,
                max_symlink,
                naming,
                true,
            ),
            _ => Ok(Outcome::Use),
        }
    }

    fn encoding(self, reader: Option<&Reader<'_>>, key: &[u8], current: &[u8]) -> Encoding {
        let Some(reader) = reader else {
            return Encoding::Native;
        };
        if matches!(self, Self::Binary) || reader.extended(key) != Some(current) {
            return Encoding::Native;
        }
        match reader.extended(b"hdrcharset") {
            Some(b"BINARY") => Encoding::Native,
            None | Some(b"ISO-IR 10646 2000 UTF-8" | b"UTF-8") => Encoding::Utf8,
            Some(_) if matches!(self, Self::Utf8) => Encoding::Native,
            Some(_) => Encoding::Unknown,
        }
    }

    fn path(
        self,
        name: &mut Vec<u8>,
        encoding: Encoding,
        component: usize,
        total: usize,
        naming: &mut Naming<'_>,
        target: bool,
    ) -> Result<Outcome, u32> {
        if valid(name, encoding, component, total) {
            return Ok(Outcome::Use);
        }
        let replacement = match self {
            Self::Rename => match naming.repair(name, target)? {
                Some(answer) if answer == b"." => None,
                Some(answer) => Some(answer),
                None => return Ok(Outcome::Skip),
            },
            Self::Write if !matches!(encoding, Encoding::Unknown) => {
                let mut translated = if matches!(encoding, Encoding::Utf8) {
                    String::from_utf8_lossy(name).into_owned().into_bytes()
                } else {
                    name.clone()
                };
                if translated.contains(&0) {
                    translated = translated
                        .split(|&byte| byte == 0)
                        .collect::<Vec<_>>()
                        .join("�".as_bytes());
                }
                Some(translated)
            }
            _ => None,
        };
        if let Some(replacement) = replacement {
            if valid(&replacement, Encoding::Native, component, total) {
                *name = replacement;
                return Ok(Outcome::Use);
            }
        }
        let printable: Vec<_> = name
            .iter()
            .copied()
            .flat_map(core::ascii::escape_default)
            .collect();
        diagnostic(
            NAME,
            &printable,
            if target {
                b"invalid archive link name"
            } else {
                b"invalid archive pathname encoding or length"
            },
        );
        Ok(Outcome::Reject)
    }
}

pub(super) fn native_valid(member: &Member, component: usize, symlink: usize) -> bool {
    valid(&member.name, Encoding::Native, component, PATH_MAX - 1)
        && match member.kind {
            Kind::Hardlink => valid(&member.target, Encoding::Native, component, PATH_MAX - 1),
            Kind::Symlink => valid(&member.target, Encoding::Native, usize::MAX, symlink),
            _ => true,
        }
}

fn valid(name: &[u8], encoding: Encoding, component: usize, total: usize) -> bool {
    name.len() <= total
        && !name.contains(&0)
        && match encoding {
            Encoding::Native => true,
            Encoding::Utf8 => core::str::from_utf8(name).is_ok(),
            Encoding::Unknown => false,
        }
        && (name.len() <= component
            || name
                .split(|&byte| byte == b'/')
                .all(|part| part.len() <= component))
}

pub(super) fn limits(root: i32) -> (usize, usize) {
    use dcpu32_user::config::{PC_NAME_MAX, PC_SYMLINK_MAX, fpathconf};
    let limit = |key| {
        fpathconf(root, key)
            .ok()
            .flatten()
            .and_then(|n| usize::try_from(n).ok())
    };
    (
        limit(PC_NAME_MAX).unwrap_or(NAME_MAX),
        limit(PC_SYMLINK_MAX)
            .unwrap_or(PATH_MAX - 1)
            .min(PATH_MAX - 1),
    )
}
