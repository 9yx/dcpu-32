use super::timestamp::{self, Kind, TIMESTAMP_BYTES};
use super::volume::{le16, le32, le64};
use super::{Stream, Volume};
use crate::{
    block::BlockDevice, stat::Timespec, EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOSPC, ENOTSUP,
};

const ENTRY_SIZE: usize = 32;
const MAX_DIRECTORY: u64 = 256 * 1024 * 1024;
const MAX_NAME: usize = 255;
const UPCASE_ENTRIES: usize = 1 << 16;

// exFAT Vendor Extension, specification §7.8. The GUID identifies version 1
// of the DCPU-32 Unix entry. Regular entries store uid/gid, backing entries
// add a link count, and aliases encode the backing object's inode number.
const UNIX_GUID: [u8; 16] = [
    0xa5, 0x33, 0xaf, 0xa1, 0x3e, 0x72, 0x47, 0x4e, 0x82, 0x7b, 0x9c, 0xa4, 0x11, 0x7e, 0x2b, 0x99,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Device {
    pub block: bool,
    pub number: u32,
}

impl Device {
    const GUID: [u8; 16] = [
        0xd1, 0x04, 0xc3, 0x6e, 0x85, 0x11, 0x6b, 0x46, 0x84, 0x0d, 0x44, 0x43, 0x50, 0x55, 0x32, 0x01,
    ];

    fn matches(record: &[u8; ENTRY_SIZE]) -> bool {
        record[0] == 0xe0 && record[2..18] == Self::GUID
    }

    fn decode(record: &[u8; ENTRY_SIZE]) -> Result<Self, u32> {
        if record[1] != 0 || !matches!(record[18], 1 | 2) || record[23..] != [0; 9] {
            return Err(EIO);
        }
        Ok(Self { block: record[18] == 2, number: le32(record, 19) })
    }

    pub(super) fn encode(self) -> [u8; ENTRY_SIZE] {
        let mut record = [0; ENTRY_SIZE];
        record[0] = 0xe0;
        record[2..18].copy_from_slice(&Self::GUID);
        record[18] = 1 + u8::from(self.block);
        record[19..23].copy_from_slice(&self.number.to_le_bytes());
        record
    }
}

pub(super) struct ChangeTime;

impl ChangeTime {
    // A second Vendor Extension keeps the inode's change time independent
    // of the base format's creation, access and modification timestamps.
    const GUID: [u8; 16] = [
        0x57, 0xd6, 0x9a, 0x2c, 0x62, 0xa2, 0x3e, 0x45, 0x93, 0xcc, 0x44, 0x43, 0x50, 0x55, 0x32,
        0x01,
    ];

    pub(super) fn matches(record: &[u8; ENTRY_SIZE]) -> bool {
        record[0] == 0xe0 && record[2..18] == Self::GUID
    }

    fn decode(record: &[u8; ENTRY_SIZE]) -> Result<Timespec, u32> {
        let nsec = le32(record, 26);
        if record[1] != 0 || record[30..] != [1, 0] || nsec >= 1_000_000_000 {
            return Err(EIO);
        }
        Ok(Timespec::new(le64(record, 18) as i64, nsec as i32))
    }

    pub(super) fn encode(time: Timespec) -> [u8; ENTRY_SIZE] {
        let mut record = [0; ENTRY_SIZE];
        record[0] = 0xe0;
        record[2..18].copy_from_slice(&Self::GUID);
        record[18..26].copy_from_slice(&time.tv_sec.to_le_bytes());
        record[26..30].copy_from_slice(&time.tv_nsec.to_le_bytes());
        record[30] = 1;
        record
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UnixMetadata {
    pub uid: u32,
    pub gid: u32,
    pub symlink: bool,
    pub fifo: bool,
    pub socket: bool,
    pub device: Option<Device>,
    pub links: Links,
    pub mode: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Links {
    #[default]
    None,
    Alias(u64),
    Backing(u32),
    Store,
}

impl UnixMetadata {
    pub(super) fn matches(record: &[u8; ENTRY_SIZE]) -> bool {
        record[0] == 0xe0 && record[2..18] == UNIX_GUID
    }

    fn decode(record: &[u8; ENTRY_SIZE]) -> Result<(Self, bool), u32> {
        if record[1] != 0 {
            return Err(EIO);
        }
        // Odd byte 18 denotes the original encoding. Otherwise the spare
        // bits of bytes 18/19 encode a 12-bit mode, including mode zero.
        let kind = record[19] & 7;
        // A set mode marker for kinds 6/7 identifies sockets. Older
        // readers reject this combination, which they reserved.
        let socket = kind >= 6 && record[18] & 1 != 0;
        let mode = match record[18] {
            1 if record[19] < 6 => None,
            byte if byte & 1 == 0 || socket => Some(u16::from(byte >> 1) | (u16::from(record[19] >> 3) << 7)),
            _ => return Err(EIO),
        };
        let extra = le32(record, 28);
        let mut uid = le32(record, 20);
        let mut gid = le32(record, 24);
        // Reserved Unix combinations make an incomplete device entry invalid
        // and prevent readers without device support from treating it as data.
        let has_device = matches!(kind, 2 if extra == u32::MAX) || (kind == 5 && extra != 0);
        let (symlink, links) = match kind {
            2 if has_device => (false, Links::None),
            5 if has_device => (false, Links::Backing(extra)),
            kind @ 0..=1 if extra == 0 => (kind == 1, Links::None),
            2 if extra == 0 => {
                let inode = le64(record, 20);
                if inode <= 1 {
                    return Err(EIO);
                }
                uid = 0;
                gid = 0;
                (false, Links::Alias(inode))
            }
            kind @ 3..=4 if extra != 0 => (kind == 4, Links::Backing(extra)),
            5 if uid == 0 && gid == 0 && extra == 0 => (false, Links::Store),
            6 if extra == 0 => (false, Links::None),
            7 if extra != 0 => (false, Links::Backing(extra)),
            _ => return Err(EIO),
        };
        Ok((Self {
            uid,
            gid,
            symlink,
            fifo: kind >= 6 && !socket,
            socket,
            device: None,
            links,
            mode,
        }, has_device))
    }

    pub(super) fn encode(self) -> [u8; ENTRY_SIZE] {
        let mut record = [0; ENTRY_SIZE];
        record[0] = 0xe0;
        record[2..18].copy_from_slice(&UNIX_GUID);
        record[18] = 1;
        record[20..24].copy_from_slice(&self.uid.to_le_bytes());
        record[24..28].copy_from_slice(&self.gid.to_le_bytes());
        let special = self.fifo || self.socket;
        record[19] = match self.links {
            Links::None if self.device.is_some() => {
                record[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
                2
            }
            Links::None => if special { 6 } else { u8::from(self.symlink) },
            Links::Alias(inode) => {
                record[20..28].copy_from_slice(&inode.to_le_bytes());
                2
            }
            Links::Backing(count) => {
                record[28..32].copy_from_slice(&count.to_le_bytes());
                if self.device.is_some() { 5 } else if special { 7 } else { 3 + u8::from(self.symlink) }
            }
            Links::Store => 5,
        };
        if let Some(mode) = self.mode {
            record[18] = ((mode & 0x7f) << 1) as u8 | u8::from(self.socket);
            record[19] |= ((mode >> 7) << 3) as u8;
        }
        record
    }
}

pub(super) fn attributes_for_mode(attributes: u16, unix: Option<UnixMetadata>) -> u16 {
    match unix.and_then(|unix| unix.mode) {
        Some(mode) => (attributes & !1) | u16::from(mode & 0o222 == 0),
        None => attributes,
    }
}

pub type UpcaseTable = [u16; UPCASE_ENTRIES];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub stream: Stream,
    pub attributes: u16,
    /// Offset of the primary entry in the containing directory stream.
    pub offset: u64,
    pub next_offset: u64,
    pub name_length: u8,
    pub timestamps: [u8; TIMESTAMP_BYTES],
    pub unix: Option<UnixMetadata>,
    pub ctime: Option<Timespec>,
}

impl Entry {
    pub fn is_directory(self) -> bool {
        self.attributes & 0x10 != 0
    }

    pub fn is_symlink(self) -> bool {
        self.unix.is_some_and(|unix| unix.symlink)
    }

    pub fn is_fifo(self) -> bool {
        self.unix.is_some_and(|unix| unix.fifo)
    }

    pub fn is_socket(self) -> bool {
        self.unix.is_some_and(|unix| unix.socket)
    }

    pub fn is_special(self) -> bool {
        self.unix.is_some_and(|unix| unix.fifo || unix.socket || unix.device.is_some())
    }

    pub fn links(self) -> Links {
        self.unix.unwrap_or_default().links
    }

    pub fn change_time(self) -> Timespec {
        self.ctime.unwrap_or_else(|| {
            let [_, modified, created] = self.times();
            if (modified.tv_sec, modified.tv_nsec) >= (created.tv_sec, created.tv_nsec) {
                modified
            } else {
                created
            }
        })
    }

    pub fn times(self) -> [Timespec; 3] {
        [Kind::Accessed, Kind::Modified, Kind::Created]
            .map(|kind| timestamp::decode(&self.timestamps, kind))
    }
}

/// A validated exFAT volume, including its system streams and name mapping.
pub struct Filesystem<'a, D> {
    pub(super) volume: Volume<D>,
    pub(super) root: Stream,
    pub(super) bitmap: Stream,
    pub(super) inactive_bitmap: Option<Stream>,
    pub(super) upcase_stream: Stream,
    pub(super) orphaned: u32,
    pub(super) grouped_update: bool,
    pub(super) clock: Option<fn() -> Result<Timespec, u32>>,
    pub(super) upcase: &'a UpcaseTable,
    pub(super) texfat_workspace: Option<(&'a mut [u8], &'a mut [super::RepairCursor])>,
}

pub(super) struct SystemFiles {
    root: Stream,
    pub(super) bitmaps: [Option<Stream>; 2],
    upcase: (Stream, u32),
}

struct LabelSlots {
    current: Option<(u64, [u8; ENTRY_SIZE])>,
    free: Option<(u64, bool)>,
}

impl<'a, D: BlockDevice> Filesystem<'a, D> {
    pub fn mount(
        disk: D,
        start: u64,
        blocks: u64,
        upcase: &'a mut UpcaseTable,
    ) -> Result<Self, u32> {
        Self::from_volume(Volume::mount(disk, start, blocks)?, upcase, true)
    }

    /// Mount a raw volume or the first exFAT data partition.
    pub fn mount_disk(disk: D, upcase: &'a mut UpcaseTable) -> Result<Self, u32> {
        Self::from_volume(Volume::mount_disk(disk)?, upcase, true)
    }

    pub(super) fn from_volume(
        mut volume: Volume<D>,
        upcase: &'a mut UpcaseTable,
        check_bitmap: bool,
    ) -> Result<Self, u32> {
        let geometry = volume.geometry();
        let SystemFiles {
            root,
            bitmaps,
            upcase: (upcase_stream, checksum),
        } = read_system_files(&mut volume)?;
        let bitmap = bitmaps[geometry.active_fat as usize].ok_or(EIO)?;
        if bitmap.data_length < u64::from(geometry.cluster_count).div_ceil(8) {
            return Err(EIO);
        }
        load_upcase(&mut volume, upcase_stream, checksum, upcase)?;
        let mut filesystem = Self {
            volume,
            root,
            bitmap,
            inactive_bitmap: bitmaps[(geometry.active_fat ^ 1) as usize],
            upcase_stream,
            orphaned: 0,
            grouped_update: false,
            clock: None,
            upcase,
            texfat_workspace: None,
        };
        if check_bitmap {
            for stream in [root, bitmap, upcase_stream] {
                filesystem.validate_allocation(stream)?;
            }
        }
        Ok(filesystem)
    }

    pub fn with_clock(mut self, clock: fn() -> Result<Timespec, u32>) -> Self {
        self.clock = Some(clock);
        self
    }
    pub fn with_texfat_workspace(
        mut self,
        claimed: &'a mut [u8],
        stack: &'a mut [super::RepairCursor],
    ) -> Self {
        self.texfat_workspace = Some((claimed, stack));
        self
    }

    pub fn root(&self) -> Stream {
        self.root
    }

    pub fn cluster_size(&self) -> u32 {
        self.volume.geometry().cluster_size()
    }

    pub fn geometry(&self) -> super::Geometry {
        self.volume.geometry()
    }

    /// Read the UTF-16 label, zero-padded to eleven code units.
    pub fn volume_label(&mut self) -> Result<[u16; 11], u32> {
        match self.label_slots()?.current {
            Some((_, record)) => decode_label(&record),
            None => Ok([0; 11]),
        }
    }

    /// Set or clear a volume label on a clean and exclusively held offline volume.
    pub fn set_volume_label(&mut self, label: &str) -> Result<bool, u32> {
        let record = label_record(label)?;
        let slots = self.label_slots()?;
        let (offset, was_end) = if let Some((offset, current)) = slots.current {
            decode_label(&current)?;
            let end = 2 + usize::from(record[1]) * 2;
            if current[..end] == record[..end] {
                return Ok(false);
            }
            (offset, false)
        } else {
            if label.is_empty() {
                return Ok(false);
            }
            slots.free.ok_or(ENOSPC)?
        };
        let next = offset + ENTRY_SIZE as u64;
        let mut next_kind = [0];
        if was_end
            && next < self.root.data_length
            && self.volume.read(self.root, next, &mut next_kind)? != 1
        {
            return Err(EIO);
        }
        self.volume.begin_directory_update()?;
        if next_kind[0] != 0 {
            // Keep the new end marker durable before publishing the label.
            self.volume.write_bytes(self.root, next, 1, Some(&[0]))?;
            self.volume.flush()?;
        }
        self.volume
            .write_bytes(self.root, offset, ENTRY_SIZE as u64, Some(&record))?;
        self.volume.finish_update(false)?;
        Ok(true)
    }

    fn label_slots(&mut self) -> Result<LabelSlots, u32> {
        let mut result = LabelSlots {
            current: None,
            free: None,
        };
        let mut entries = Directory::new(self.root, 0)?;
        loop {
            let offset = entries.offset;
            let Some(record) = entries.next(&mut self.volume)? else {
                if offset < self.root.data_length && result.free.is_none() {
                    result.free = Some((offset, true));
                }
                break;
            };
            match record[0] {
                1..=0x7f if result.free.is_none() => result.free = Some((offset, false)),
                0x83 => {
                    if result.current.replace((offset, record)).is_some() {
                        return Err(EIO);
                    }
                }
                kind => entries.skip_primary(&mut self.volume, kind, record[1], true)?,
            }
        }
        Ok(result)
    }

    pub fn free_clusters(&mut self) -> Result<u32, u32> {
        let mut remaining = self.geometry().cluster_count;
        let mut free = 0;
        let mut offset = 0;
        let mut block = [0; 512];
        while remaining != 0 {
            let count = self.volume.read(self.bitmap, offset, &mut block)?;
            if count == 0 {
                return Err(EIO);
            }
            for byte in block[..count].iter().copied() {
                let bits = remaining.min(8);
                let mask = (1u16 << bits) - 1;
                free += bits - (u16::from(byte) & mask).count_ones();
                remaining -= bits;
                if remaining == 0 {
                    break;
                }
            }
            offset += count as u64;
        }
        Ok(free)
    }

    pub fn cluster_allocated(&mut self, cluster: u32) -> Result<bool, u32> {
        if !(2..=self.volume.geometry().cluster_count + 1).contains(&cluster) {
            return Err(EINVAL);
        }
        let index = cluster - 2;
        let mut byte = [0];
        self.volume
            .read(self.bitmap, u64::from(index / 8), &mut byte)?;
        Ok(byte[0] & (1 << (index % 8)) != 0)
    }

    pub(super) fn validate_allocation(&mut self, stream: Stream) -> Result<(), u32> {
        let count = self.volume.stream_clusters(stream)?;
        let mut cluster = stream.first_cluster;
        for index in 0..count {
            if !self.cluster_allocated(cluster)? {
                return Err(EIO);
            }
            if stream.contiguous {
                cluster += 1;
            } else {
                let next = self.volume.fat_next(cluster)?;
                if index + 1 == count {
                    return if next.is_none() { Ok(()) } else { Err(EIO) };
                }
                cluster = next.ok_or(EIO)?;
            }
        }
        Ok(())
    }

    pub fn read(&mut self, entry: Entry, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        self.volume.read(entry.stream, offset, output)
    }

    /// Return the next live file set and write its name in UTF-16.
    /// The next cookie is an entry-aligned byte offset in this directory.
    pub fn next_entry(
        &mut self,
        directory: Stream,
        offset: u64,
        name: &mut [u16; MAX_NAME],
    ) -> Result<Option<Entry>, u32> {
        let mut entries = Directory::new(directory, offset)?;
        while let Some((entry, supported)) =
            next_file(&mut self.volume, &mut entries, self.root, self.upcase, name)?
        {
            if supported {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    pub fn lookup(&mut self, directory: Stream, name: &str) -> Result<Entry, u32> {
        let mut wanted = [0; MAX_NAME];
        let mut length = 0;
        for unit in name.encode_utf16() {
            if !valid_name_unit(unit) {
                return Err(EINVAL);
            }
            *wanted.get_mut(length).ok_or(ENAMETOOLONG)? = self.upcase[unit as usize];
            length += 1;
        }
        if length == 0 {
            return Err(ENOENT);
        }
        let mut entries = Directory::new(directory, 0)?;
        let mut disk_name = [0; MAX_NAME];
        while let Some((entry, supported)) = next_file(
            &mut self.volume,
            &mut entries,
            self.root,
            self.upcase,
            &mut disk_name,
        )? {
            if length == entry.name_length as usize
                && disk_name[..length]
                    .iter()
                    .map(|&unit| self.upcase[unit as usize])
                    .eq(wanted[..length].iter().copied())
            {
                if !supported {
                    return Err(ENOTSUP);
                }
                self.volume.validate_stream(entry.stream)?;
                return Ok(entry);
            }
        }
        Err(ENOENT)
    }
}

pub(super) fn read_system_files<D: BlockDevice>(
    volume: &mut Volume<D>,
) -> Result<SystemFiles, u32> {
    let geometry = volume.geometry();
    let cluster_size = u64::from(geometry.cluster_size());
    let root_clusters =
        volume.chain_length(geometry.root_cluster, (MAX_DIRECTORY / cluster_size) as u32)?;
    let root = Stream {
        first_cluster: geometry.root_cluster,
        data_length: u64::from(root_clusters) * cluster_size,
        valid_data_length: u64::from(root_clusters) * cluster_size,
        contiguous: false,
    };

    let mut bitmaps = [None; 2];
    let mut upcase_entry = None;
    let mut entries = Directory::new(root, 0)?;
    while let Some(entry) = entries.next(volume)? {
        match entry[0] {
            0x81 => {
                let index = (entry[1] & 1) as usize;
                if index >= geometry.fat_count as usize
                    || bitmaps[index].replace(system_stream(&entry)).is_some()
                {
                    return Err(EIO);
                }
            }
            0x82 if upcase_entry.is_none() => {
                upcase_entry = Some((system_stream(&entry), le32(&entry, 4)));
            }
            0x82 => return Err(EIO),
            kind => entries.skip_primary(volume, kind, entry[1], true)?,
        }
    }
    if bitmaps[..geometry.fat_count as usize]
        .iter()
        .any(Option::is_none)
    {
        return Err(EIO);
    }
    Ok(SystemFiles {
        root,
        bitmaps,
        upcase: upcase_entry.ok_or(EIO)?,
    })
}

fn system_stream(entry: &[u8; ENTRY_SIZE]) -> Stream {
    let length = le64(entry, 24);
    Stream {
        first_cluster: le32(entry, 20),
        data_length: length,
        valid_data_length: length,
        contiguous: false,
    }
}

fn next_file<D: BlockDevice>(
    volume: &mut Volume<D>,
    entries: &mut Directory,
    root: Stream,
    upcase: &UpcaseTable,
    name: &mut [u16; MAX_NAME],
) -> Result<Option<(Entry, bool)>, u32> {
    while let Some(primary) = entries.next(volume)? {
        if primary[0] == 0x85 {
            return read_set(volume, entries, &primary, upcase, name, SetRepair::None).map(Some);
        }
        entries.skip_primary(volume, primary[0], primary[1], entries.stream == root)?;
    }
    Ok(None)
}

pub(super) enum SetRepair<'a> {
    None,
    NameHash(&'a mut Option<(u16, u16)>),
    LinkCount(&'a mut bool),
}

pub(super) fn read_set<D: BlockDevice>(
    volume: &mut Volume<D>,
    entries: &mut Directory,
    primary: &[u8; ENTRY_SIZE],
    upcase: &UpcaseTable,
    name: &mut [u16; MAX_NAME],
    repair: SetRepair<'_>,
) -> Result<(Entry, bool), u32> {
    let offset = entries.offset - ENTRY_SIZE as u64;
    let count = usize::from(primary[1]);
    if count < 2 {
        return Err(EIO);
    }
    let stream_entry = entries.next(volume)?.ok_or(EIO)?;
    let length = usize::from(stream_entry[3]);
    let name_entries = length.div_ceil(15);
    if stream_entry[0] != 0xc0 || stream_entry[1] & 1 == 0 || length == 0 || count <= name_entries {
        return Err(EIO);
    }
    let mut checksum = checksum16(0, &primary[..2]);
    checksum = checksum16(checksum, &primary[4..]);
    checksum = checksum16(checksum, &stream_entry);
    let mut stored = 0;
    for _ in 0..name_entries {
        let entry = entries.next(volume)?.ok_or(EIO)?;
        if entry[0] != 0xc1 {
            return Err(EIO);
        }
        checksum = checksum16(checksum, &entry);
        for pair in entry[2..].chunks_exact(2).take(length - stored) {
            let unit = le16(pair, 0);
            if !valid_name_unit(unit) {
                return Err(EIO);
            }
            name[stored] = unit;
            stored += 1;
        }
    }
    let mut supported = true;
    let mut unix = None;
    let mut device = None;
    let mut ctime = None;
    for _ in name_entries + 1..count {
        let secondary = entries.next(volume)?.ok_or(EIO)?;
        if secondary[0] & 0xc0 != 0xc0 {
            return Err(EIO);
        }
        supported &= secondary[0] & 0x20 != 0;
        if UnixMetadata::matches(&secondary)
            && unix.replace(UnixMetadata::decode(&secondary)?).is_some()
        {
            return Err(EIO);
        }
        if Device::matches(&secondary) && device.replace(Device::decode(&secondary)?).is_some() {
            return Err(EIO);
        }
        if ChangeTime::matches(&secondary)
            && ctime.replace(ChangeTime::decode(&secondary)?).is_some()
        {
            return Err(EIO);
        }
        checksum = checksum16(checksum, &secondary);
    }
    let unix = match unix {
        Some((mut unix, has_device)) if has_device == device.is_some() => {
            if has_device && unix.mode.is_none() {
                return Err(EIO);
            }
            unix.device = device;
            Some(unix)
        }
        None if device.is_none() => None,
        _ => return Err(EIO),
    };
    if name[..length] == [46] || name[..length] == [46, 46] {
        return Err(EIO);
    }
    let expected_hash = name_hash(upcase, &name[..length]);
    if expected_hash != le16(&stream_entry, 4) {
        let SetRepair::NameHash(repair_hash) = repair else {
            return Err(EIO);
        };
        if char::decode_utf16(name[..length].iter().copied()).any(|unit| unit.is_err()) {
            return Err(EIO);
        }
        let mut corrected = checksum16(checksum16(0, &primary[..2]), &primary[4..]);
        let mut extension = stream_entry;
        extension[4..6].copy_from_slice(&expected_hash.to_le_bytes());
        corrected = checksum16(corrected, &extension);
        for position in (offset + 2 * ENTRY_SIZE as u64..entries.offset).step_by(ENTRY_SIZE) {
            let mut record = [0; ENTRY_SIZE];
            if volume.read(entries.stream, position, &mut record)? != ENTRY_SIZE {
                return Err(EIO);
            }
            corrected = checksum16(corrected, &record);
        }
        if checksum != le16(primary, 2) && corrected != le16(primary, 2) {
            return Err(EIO);
        }
        *repair_hash = Some((expected_hash, corrected));
    } else if checksum != le16(primary, 2) {
        match repair {
            SetRepair::LinkCount(mismatch)
                if matches!(unix.map(|metadata| metadata.links), Some(Links::Backing(_))) =>
            {
                *mismatch = true;
            }
            _ => return Err(EIO),
        }
    }
    let stream = Stream {
        first_cluster: le32(&stream_entry, 20),
        data_length: le64(&stream_entry, 24),
        valid_data_length: le64(&stream_entry, 8),
        contiguous: stream_entry[1] & 2 != 0,
    };
    let attributes = le16(primary, 4);
    match unix.unwrap_or_default().links {
        Links::Alias(_)
            if attributes & 0x10 != 0
                || stream.first_cluster != 0
                || stream.data_length != 0
                || stream.valid_data_length != 0
                || stream.contiguous =>
        {
            return Err(EIO)
        }
        Links::Backing(_) if attributes & 0x10 != 0 => return Err(EIO),
        Links::Store if attributes & 0x10 == 0 => return Err(EIO),
        _ => (),
    }
    if unix.is_some_and(|unix| unix.symlink)
        && (attributes & 0x10 != 0
            || stream.data_length == 0
            || stream.data_length > (crate::PATH_MAX - 1) as u64
            || stream.valid_data_length != stream.data_length)
    {
        return Err(EIO);
    }
    if unix.is_some_and(|unix| unix.fifo || unix.socket || unix.device.is_some())
        && (attributes & 0x10 != 0
            || stream.first_cluster != 0
            || stream.data_length != 0
            || stream.valid_data_length != 0
            || stream.contiguous)
    {
        return Err(EIO);
    }
    if attributes & 0x10 != 0
        && (stream.data_length > MAX_DIRECTORY
            || stream.valid_data_length != stream.data_length
            || stream.data_length % u64::from(volume.geometry().cluster_size()) != 0)
    {
        return Err(EIO);
    }
    Ok((
        Entry {
            stream,
            attributes,
            offset,
            next_offset: entries.offset,
            name_length: length as u8,
            timestamps: primary[8..25].try_into().unwrap(),
            unix,
            ctime,
        },
        supported,
    ))
}

pub(super) fn checksum16(sum: u16, bytes: &[u8]) -> u16 {
    bytes.iter().fold(sum, |sum, &byte| {
        sum.rotate_right(1).wrapping_add(u16::from(byte))
    })
}

pub(super) fn name_hash(upcase: &UpcaseTable, name: &[u16]) -> u16 {
    name.iter().fold(0, |hash, &unit| {
        checksum16(hash, &upcase[unit as usize].to_le_bytes())
    })
}

pub(super) fn valid_name_unit(unit: u16) -> bool {
    unit > 0x1f && (unit > 0x7f || !b"\"*/:<>?\\|".contains(&(unit as u8)))
}

/// Replace an unambiguous label record with an explicitly supplied label.
/// A preexisting dirty flag is preserved for full volume verification.
pub fn repair_label<D: BlockDevice>(
    volume: Volume<D>,
    upcase: &mut UpcaseTable,
    label: &str,
) -> Result<bool, u32> {
    let replacement = label_record(label)?;
    let mut fs = Filesystem::from_volume(volume, upcase, true)?;
    let (offset, current) = fs.label_slots()?.current.ok_or(ENOENT)?;
    if current == replacement {
        return Ok(false);
    }
    let keep_dirty = fs.volume.begin_offline_directory_repair()?;
    fs.volume
        .write_bytes(fs.root, offset, ENTRY_SIZE as u64, Some(&replacement))?;
    fs.volume.finish_update(keep_dirty)?;
    Ok(true)
}

fn decode_label(record: &[u8; ENTRY_SIZE]) -> Result<[u16; 11], u32> {
    let count = usize::from(record[1]);
    let mut units = [0; 11];
    let label = units.get_mut(..count).ok_or(EIO)?;
    for (unit, bytes) in label.iter_mut().zip(record[2..].chunks_exact(2)) {
        *unit = u16::from_le_bytes(bytes.try_into().unwrap());
    }
    if label.iter().any(|&unit| !valid_name_unit(unit))
        || char::decode_utf16(label.iter().copied()).any(|character| character.is_err())
    {
        return Err(EIO);
    }
    Ok(units)
}

pub(super) fn label_record(label: &str) -> Result<[u8; ENTRY_SIZE], u32> {
    let mut record = [0; ENTRY_SIZE];
    record[0] = 0x83;
    for (index, unit) in label.encode_utf16().enumerate() {
        if index == 11 {
            return Err(ENAMETOOLONG);
        }
        if !valid_name_unit(unit) {
            return Err(EINVAL);
        }
        record[2 + index * 2..4 + index * 2].copy_from_slice(&unit.to_le_bytes());
        record[1] += 1;
    }
    Ok(record)
}

fn load_upcase<D: BlockDevice>(
    volume: &mut Volume<D>,
    stream: Stream,
    expected_checksum: u32,
    table: &mut UpcaseTable,
) -> Result<(), u32> {
    if stream.data_length == 0
        || stream.data_length & 1 != 0
        || stream.data_length > (UPCASE_ENTRIES * 4) as u64
    {
        return Err(EIO);
    }
    volume.stream_clusters(stream)?;
    let mut cursor = 0usize;
    let mut offset = 0;
    let mut checksum = 0u32;
    let mut run = false;
    let mut sector = [0; 512];
    while offset < stream.data_length {
        let read = volume.read(stream, offset, &mut sector)?;
        for pair in sector[..read].chunks_exact(2) {
            for &byte in pair {
                checksum = checksum.rotate_right(1).wrapping_add(u32::from(byte));
            }
            let word = le16(pair, 0);
            if run {
                let end = cursor.checked_add(word as usize).ok_or(EIO)?;
                if word == 0 || end > table.len() {
                    return Err(EIO);
                }
                for (index, unit) in table[cursor..end].iter_mut().enumerate() {
                    *unit = (cursor + index) as u16;
                }
                cursor = end;
                run = false;
            } else if word == u16::MAX && cursor != table.len() - 1 {
                run = true;
            } else {
                *table.get_mut(cursor).ok_or(EIO)? = word;
                cursor += 1;
            }
        }
        offset += read as u64;
    }
    if run
        || cursor != table.len()
        || checksum != expected_checksum
        || (0..=127).any(|unit: u8| table[unit as usize] != u16::from(unit.to_ascii_uppercase()))
    {
        return Err(EIO);
    }
    Ok(())
}

pub(super) struct Directory {
    stream: Stream,
    offset: u64,
    sector_offset: u64,
    sector: [u8; 512],
}

impl Directory {
    pub(super) fn new(stream: Stream, offset: u64) -> Result<Self, u32> {
        if offset % ENTRY_SIZE as u64 != 0 || stream.data_length > MAX_DIRECTORY {
            return Err(EINVAL);
        }
        Ok(Self {
            stream,
            offset,
            sector_offset: u64::MAX,
            sector: [0; 512],
        })
    }

    pub(super) fn next<D: BlockDevice>(
        &mut self,
        volume: &mut Volume<D>,
    ) -> Result<Option<[u8; ENTRY_SIZE]>, u32> {
        if self.offset >= self.stream.data_length {
            return Ok(None);
        }
        let sector_offset = self.offset & !511;
        if self.sector_offset != sector_offset {
            if volume.read(self.stream, sector_offset, &mut self.sector)? != self.sector.len() {
                return Err(EIO);
            }
            self.sector_offset = sector_offset;
        }
        let begin = (self.offset - sector_offset) as usize;
        let entry = self.sector[begin..begin + ENTRY_SIZE].try_into().unwrap();
        self.offset += ENTRY_SIZE as u64;
        if self.sector[begin] == 0 {
            return Ok(None);
        }
        Ok(Some(entry))
    }

    fn skip_primary<D: BlockDevice>(
        &mut self,
        volume: &mut Volume<D>,
        kind: u8,
        count: u8,
        root: bool,
    ) -> Result<(), u32> {
        match kind {
            0x00..=0x7f => Ok(()),
            0x81..=0x83 if root => Ok(()),
            0x85 | 0xa0..=0xbf => {
                for _ in 0..count {
                    if self.next(volume)?.ok_or(EIO)?[0] & 0xc0 != 0xc0 {
                        return Err(EIO);
                    }
                }
                Ok(())
            }
            0xe0..=0xff => Ok(()),
            _ => Err(ENOTSUP),
        }
    }
}
