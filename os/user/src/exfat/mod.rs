//! On-disk exFAT structures over the user-space sector port.

mod directory;
mod format;
mod mutation;
mod repair;
mod timestamp;
pub(crate) use timestamp::ACCESS_RESOLUTION_NS;
mod volume;
pub(crate) use volume::WriteData;

pub use directory::{repair_label, Device, Entry, Filesystem, Links, UnixMetadata, UpcaseTable};
pub use format::{
    format, format_texfat, format_with_options, format_with_sector_size, FormatOptions,
};
pub(crate) use mutation::{
    encode_name, stream_and_checksum_fit_sector, validate_symlink_target, EntryParent, Resize,
};
pub use repair::{
    find_orphan_extents, find_unlinked_backings, repair_allocation_bitmap, repair_clean,
    repair_links, repair_metadata, OrphanExtent, RepairCursor, RepairEdit, RepairLink,
};
pub use volume::{
    repair_disk_boot, restore_disk_primary_boot, restore_primary_boot, BootRepair, Geometry,
    Stream, Volume,
};

// pathconf reports the maximum as a signed guest long.
pub(crate) const LINK_MAX: u32 = i32::MAX as u32;

pub(crate) fn next_link_count(links: Links) -> Result<u32, u32> {
    match links {
        Links::Backing(count) if count >= LINK_MAX => Err(crate::EMLINK),
        Links::Backing(count) => Ok(count + 1),
        _ => Ok(2),
    }
}

pub(crate) const LINK_STORE_NAME: &str = "$DCPU32.LINKS";

pub(crate) fn link_backing_name(inode: u64) -> [u8; 16] {
    let digits = b"0123456789ABCDEF";
    core::array::from_fn(|i| digits[((inode >> (60 - 4 * i)) & 15) as usize])
}

#[cfg(test)]
mod tests;
