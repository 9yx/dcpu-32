//! Map working operands to a project's SCCS histories.
use alloc::{borrow::Cow, vec::Vec};

use dcpu32_user::{accounts::getpwnam, stat, stat::{S_IFDIR, S_IFMT}};

use super::{split_path, Error};

#[derive(Clone, Copy)]
pub(super) struct Layout<'a> {
    pub root: &'a [u8],
    pub directory: &'a [u8],
    pub configured: bool,
}

impl Layout<'_> {
    pub const DEFAULT: Self = Self { root: b"", directory: b"SCCS", configured: false };

    pub fn rooted<'a>(self, path: &'a [u8]) -> Cow<'a, [u8]> {
        if self.root.is_empty() || path.starts_with(b"/") {
            Cow::Borrowed(path)
        } else {
            let mut result = Vec::new();
            append_directory(&mut result, self.root);
            result.extend_from_slice(path);
            Cow::Owned(result)
        }
    }

    pub fn paths(self, path: &[u8]) -> Result<(Vec<u8>, Vec<u8>, &[u8]), Error> {
        let (_, name) = split_path(path);
        let explicit = name.strip_prefix(b"s.");
        let module = explicit.unwrap_or(name);
        if module.is_empty() || matches!(module, b"." | b"..") { return Err(b"invalid file name"); }
        let working = if explicit.is_some() || self.configured { module } else { path };
        if explicit.is_some() {
            return Ok((self.rooted(path).into_owned(), working.to_vec(), module));
        }

        let (parent, _) = split_path(path);
        let mut history = self.history_directory(parent);
        history.extend_from_slice(b"s.");
        history.extend_from_slice(module);
        Ok((history, working.to_vec(), module))
    }

    pub fn history_directory(self, working_directory: &[u8]) -> Vec<u8> {
        let mut history = Vec::new();
        if self.directory.starts_with(b"/") {
            // An absolute history directory can also be specified as an s. prefix.
            let directory = if self.directory.ends_with(b"/s.") {
                &self.directory[..self.directory.len() - 2]
            } else {
                self.directory
            };
            append_directory(&mut history, directory);
        } else {
            append_directory(&mut history, &self.rooted(working_directory));
            append_directory(&mut history, self.directory);
        }
        history
    }

}

pub(super) fn project_root(project: &[u8]) -> Result<Vec<u8>, Error> {
    if !project.is_empty() && !project.contains(&b'/') {
        let mut buffer = [0; 1024];
        if let Some(user) = getpwnam(project, &mut buffer).map_err(|_| b"cannot resolve SCCS project account".as_slice())? {
            for directory in [b"src".as_slice(), b"source"] {
                let mut path = Vec::new();
                append_directory(&mut path, user.home.to_bytes());
                path.extend_from_slice(directory);
                if is_directory(&path) { return Ok(path); }
            }
        }
    }
    Ok(project.to_vec())
}

pub(super) fn is_directory(path: &[u8]) -> bool {
    stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR)
}

fn append_directory(path: &mut Vec<u8>, directory: &[u8]) {
    path.extend_from_slice(directory);
    if !directory.is_empty() && !directory.ends_with(b"/") { path.push(b'/'); }
}
