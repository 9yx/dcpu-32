//! Resolve a relative pathname whose directory has no bounded absolute name.
use super::{
    component, lookup_with_limit, AccessSubject, BlockDevice, FileSystem, FinalLink,
    LinkPath, LookupMetadata, ResolvedEntry, SearchBase, WorkingDirectory, EXECUTE, PATH_MAX, SYMLOOP_MAX,
};
use super::mounts::{DirectoryId, Location};
use crate::{ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR};

pub(super) fn resolve<D: BlockDevice, T>(
    fs: &mut FileSystem<'_, D>, base: &SearchBase, subject: AccessSubject<'_>, original: &[u8],
    final_link: FinalLink, metadata: LookupMetadata,
    use_entry: impl FnOnce(&mut FileSystem<'_, D>, ResolvedEntry<'_>) -> Result<T, u32>,
) -> Result<T, u32> {
    let mut directory = fs.start_lookup(base.directory.node(), metadata)?.ok_or(ENAMETOOLONG)?;
    let mut input = LinkPath::new(original);
    let mut start = 0;
    let mut search_authorized = base.search_authorized;
    let result = (|| loop {
        let remaining = &input.bytes()[start..];
        if directory.is_root() || remaining.starts_with(b"/") {
            // Re-enter the normal namespace at its root to honor /tmp and /dev overlays.
            let root = WorkingDirectory::ROOT.in_mount(base.directory.mount).relative();
            let remaining = if remaining.is_empty() { b"." } else { remaining };
            let found = lookup_with_limit(fs, &root, subject, remaining, final_link, SYMLOOP_MAX - input.followed, metadata)?;
            return use_entry(fs, ResolvedEntry::Path(found));
        }
        let Some(part) = component(input.bytes(), start) else {
            return use_entry(fs, ResolvedEntry::Walked { mount: base.directory.mount, node: directory.node(), handle: directory.handle() });
        };
        if !search_authorized && !subject.privileged() {
            fs.require_access(subject, directory.node(), EXECUTE)?;
        }
        start = part.next;
        let name = &input.bytes()[part.start..part.end];
        if name == b"." {
            continue;
        }
        if name == b".." && fs.mounts.translated() {
            let at = Location { mount: base.directory.mount, directory: DirectoryId::of(directory.node()) };
            let Some(origin) = fs.mounts.tree().parent_origin(at) else { continue };
            if origin != at {
                let base = fs.mounts.anchor(origin.directory)?.in_mount(origin.mount).relative();
                let found = lookup_with_limit(fs, &base, subject, &input.bytes()[part.start..], final_link,
                    SYMLOOP_MAX - input.followed, metadata)?;
                return use_entry(fs, ResolvedEntry::Path(found));
            }
        }
        let child = match fs.walk_lookup(&directory, name, metadata) {
            Err(ENOENT) if part.last => {
                return use_entry(fs, ResolvedEntry::Anchored {
                mount: base.directory.mount,
                    parent: directory.node(), parent_handle: directory.handle(), name,
                    node: None, node_handle: None, directory: part.trailing,
                });
            }
            result => result?,
        };
        let node = child.node();
        if node.is_directory() && fs.mounts.translated() {
            let at = Location { mount: base.directory.mount, directory: DirectoryId::of(node) };
            let visible = fs.mounts.tree().enter(at);
            if at != visible {
                fs.close_lookup(child);
                let base = fs.mounts.anchor(visible.directory)?.in_mount(visible.mount).relative();
                let remaining = &input.bytes()[part.next..];
                let remaining = if remaining.is_empty() { b"." } else { remaining };
                let found = lookup_with_limit(fs, &base, subject, remaining, final_link,
                    SYMLOOP_MAX - input.followed, metadata)?;
                return use_entry(fs, ResolvedEntry::Path(found));
            }
        }
        if final_link.follows(part) && fs.is_symlink(node) {
            let mut target = [0; PATH_MAX - 1];
            let expanded = if input.followed == SYMLOOP_MAX {
                Err(ELOOP)
            } else {
                fs.read_lookup_link(&child, &mut target)
                    .and_then(|count| input.replace_link(part, &target[..count]))
            };
            fs.close_lookup(child);
            expanded?;
            start = 0;
            continue;
        }
        // As in canonical lookup, let a name operation interpret its final slash.
        if !node.is_directory() && (!part.last || part.trailing && !matches!(final_link, FinalLink::Entry)) {
            fs.close_lookup(child);
            return Err(ENOTDIR);
        }
        if part.last && !child.is_root() {
            // Name operations use the parent. A lookup fid must not keep an unlinked file alive.
            let child = if matches!(final_link, FinalLink::Entry) {
                fs.close_lookup(child);
                None
            } else {
                Some(child)
            };
            let result = use_entry(fs, ResolvedEntry::Anchored {
                mount: base.directory.mount,
                parent: directory.node(), parent_handle: directory.handle(), name,
                node: Some(node), node_handle: child.as_ref().and_then(|node| node.handle()),
                directory: part.trailing,
            });
            if let Some(child) = child {
                fs.close_lookup(child);
            }
            return result;
        }
        fs.close_lookup(core::mem::replace(&mut directory, child));
        search_authorized = false;
    })();
    fs.close_lookup(directory);
    result
}
