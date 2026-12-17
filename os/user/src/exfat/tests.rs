extern crate std;

use self::std::{boxed::Box, rc::Rc, vec, vec::Vec};
use super::*;
use crate::{block::BlockDevice, EIO, EROFS};
use core::cell::{Cell, RefCell};

struct Disk(Vec<[u8; 512]>);

impl BlockDevice for Disk {
    fn capacity(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        *block = *self.0.get(lba as usize).ok_or(EIO)?;
        Ok(())
    }
}

fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn checksum(bytes: impl Iterator<Item = u8>) -> u32 {
    bytes.fold(0, |sum: u32, byte| {
        sum.rotate_right(1).wrapping_add(u32::from(byte))
    })
}

fn sum16(bytes: impl Iterator<Item = u8>) -> u16 {
    bytes.fold(0, |sum: u16, byte| {
        sum.rotate_right(1).wrapping_add(u16::from(byte))
    })
}

fn boot(disk: &mut Disk, shift: u8) -> usize {
    let blocks = 1usize << (shift - 9);
    let clusters = 256;
    let fat_length = (clusters + 2usize).div_ceil(blocks * 128);
    let heap = 24 + fat_length;
    let length = (heap + clusters).max((1 << (20 - shift)) + 1);
    disk.0.resize(length * blocks, [0; 512]);
    let block = &mut disk.0[0];
    block[..11].copy_from_slice(b"\xeb\x76\x90EXFAT   ");
    put64(block, 72, length as u64);
    put32(block, 80, 24);
    put32(block, 84, fat_length as u32);
    put32(block, 88, heap as u32);
    put32(block, 92, (length - heap) as u32);
    // For small logical sectors the FAT must hold a volume of at least 1 MiB.
    // Reserve more room for the FAT in that test layout.
    let heap = if shift == 9 {
        let fat_length = length.div_ceil(128);
        put32(block, 84, fat_length as u32);
        put32(block, 88, (24 + fat_length) as u32);
        put32(block, 92, (length - 24 - fat_length) as u32);
        24 + fat_length
    } else {
        heap
    };
    put32(block, 96, 2);
    put16(block, 104, 0x0100);
    block[108] = shift;
    block[110] = 1;
    block[112] = 255;
    put16(block, 510, 0xaa55);
    for sector in 1..=8 {
        put32(&mut disk.0[(sector + 1) * blocks - 1], 508, 0xaa55_0000);
    }
    seal_boot(disk, blocks);
    heap * blocks
}

fn seal_boot(disk: &mut Disk, blocks: usize) {
    let sum = checksum(
        disk.0[..11 * blocks]
            .iter()
            .flatten()
            .copied()
            .enumerate()
            .filter_map(|(i, byte)| (!matches!(i, 106 | 107 | 112)).then_some(byte)),
    );
    for block in &mut disk.0[11 * blocks..12 * blocks] {
        for word in block.chunks_exact_mut(4) {
            word.copy_from_slice(&sum.to_le_bytes());
        }
    }
    disk.0.copy_within(..12 * blocks, 12 * blocks);
}

fn sample() -> (Disk, usize) {
    let mut disk = Disk(vec![]);
    let heap = boot(&mut disk, 9);
    for (cluster, next) in [
        (0, 0xffff_fff8),
        (1, u32::MAX),
        (2, u32::MAX),
        (3, u32::MAX),
        (4, u32::MAX),
        (5, 7),
        (7, u32::MAX),
    ] {
        put32(&mut disk.0[24], cluster * 4, next);
    }
    let mut upcase: Vec<_> = (0u16..128)
        .map(|unit| (unit as u8).to_ascii_uppercase() as u16)
        .collect();
    // Identity up to U+00E9, map é to É, then identity through U+FFFF.
    upcase.extend([0xffff, 0xe9 - 128, 0xc9, 0xffff, u16::MAX - 0xe9]);
    let table: Vec<_> = upcase.into_iter().flat_map(u16::to_le_bytes).collect();
    disk.0[heap + 2][..table.len()].copy_from_slice(&table);
    disk.0[heap + 1][0] = 0b10_1111;
    let clusters = le32_for_test(&disk.0[0], 92);
    let root = &mut disk.0[heap];
    root[0] = 0x81;
    put32(root, 20, 3);
    put64(root, 24, u64::from(clusters).div_ceil(8));
    root[32] = 0x82;
    put32(root, 36, checksum(table.iter().copied()));
    put32(root, 52, 4);
    put64(root, 56, table.len() as u64);
    let file = &mut root[64..160];
    file[0] = 0x85;
    file[1] = 2;
    file[32] = 0xc0;
    file[33] = 1;
    file[35] = 1;
    put16(file, 36, sum16(0xc9u16.to_le_bytes().into_iter()));
    put64(file, 40, 513);
    put32(file, 52, 5);
    put64(file, 56, 600);
    file[64] = 0xc1;
    put16(file, 66, 0xe9);
    let sum = sum16(file[..2].iter().chain(&file[4..]).copied());
    put16(file, 2, sum);
    disk.0[heap + 3].fill(0x55);
    disk.0[heap + 5].fill(0x77);
    (disk, heap)
}

fn le32_for_test(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn reads_case_folded_names_fragmented_data_and_uninitialized_tail() {
    let (disk, _) = sample();
    let blocks = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, blocks, &mut upcase).unwrap();
    let root = fs.root();
    let entry = fs.lookup(root, "É").unwrap();
    let mut name = [0; 255];
    assert_eq!(fs.next_entry(root, 0, &mut name).unwrap(), Some(entry));
    assert_eq!(name[0], 0xe9);
    assert_eq!(
        fs.next_entry(root, entry.next_offset, &mut name).unwrap(),
        None
    );
    assert!(fs.cluster_allocated(5).unwrap());
    assert!(!fs.cluster_allocated(6).unwrap());
    let mut bytes = [0xcc; 100];
    assert_eq!(fs.read(entry, 510, &mut bytes), Ok(90));
    assert_eq!(&bytes[..3], &[0x55, 0x55, 0x77]);
    assert_eq!(&bytes[3..90], &[0; 87]);
    assert_eq!(&bytes[90..], &[0xcc; 10]);
}

#[test]
fn recovery_finds_large_sector_backup_when_main_geometry_is_lost() {
    let mut disk = Disk(vec![]);
    boot(&mut disk, 12);
    let capacity = disk.capacity();
    let geometry = Volume::probe(&mut disk, 0, capacity).unwrap();
    assert_eq!(geometry.sector_shift, 12);
    assert!(!geometry.from_backup);
    disk.0[0].fill(0);
    let geometry = Volume::probe(&mut disk, 0, capacity).unwrap();
    assert_eq!(geometry.sector_shift, 12);
    assert!(geometry.from_backup);
    disk.0[23 * 8 + 7][511] ^= 1;
    assert!(Volume::probe(&mut disk, 0, capacity).is_err());
}

#[test]
fn rejects_a_cyclic_stream_and_damaged_directory_checksum() {
    let (mut disk, _) = sample();
    put32(&mut disk.0[24], 7 * 4, 5);
    let blocks = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, blocks, &mut upcase).unwrap();
    assert_eq!(fs.lookup(fs.root(), "É"), Err(EIO));

    let (mut disk, heap) = sample();
    disk.0[heap][66] ^= 1;
    let mut fs = Filesystem::mount(disk, 0, blocks, &mut upcase).unwrap();
    assert_eq!(fs.lookup(fs.root(), "É"), Err(EIO));
}

#[test]
fn rejects_a_system_cluster_marked_free() {
    let (mut disk, heap) = sample();
    disk.0[heap + 1][0] &= !1;
    let blocks = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    assert!(matches!(
        Filesystem::mount(disk, 0, blocks, &mut upcase),
        Err(EIO)
    ));
}

#[test]
fn mounts_a_volume_from_an_independent_formatter_when_supplied() {
    let Some(path) = std::env::var_os("DCPU32_TEST_EXFAT_IMAGE") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.len() % 512, 0);
    let disk = Disk(
        bytes
            .chunks_exact(512)
            .map(|chunk| chunk.try_into().unwrap())
            .collect(),
    );
    let blocks = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, blocks, &mut upcase).unwrap();
    assert!(fs.cluster_allocated(fs.root().first_cluster).unwrap());
}

struct WritableDisk {
    sectors: Rc<RefCell<Disk>>,
    flushes_left: Cell<usize>,
}

impl BlockDevice for WritableDisk {
    fn capacity(&self) -> u64 {
        self.sectors.borrow().capacity()
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        self.sectors.borrow_mut().read_sector(lba, block)
    }

    fn read_only(&self) -> bool {
        false
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        *self
            .sectors
            .borrow_mut()
            .0
            .get_mut(lba as usize)
            .ok_or(EIO)? = *block;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), u32> {
        let left = self.flushes_left.get().checked_sub(1).ok_or(EIO)?;
        self.flushes_left.set(left);
        Ok(())
    }
}

struct WriteFailure {
    disk: WritableDisk,
    sector: Option<u64>,
}

impl BlockDevice for WriteFailure {
    fn capacity(&self) -> u64 {
        self.disk.capacity()
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        self.disk.read_sector(lba, block)
    }

    fn read_only(&self) -> bool {
        self.disk.read_only()
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        if self.sector == Some(lba) {
            return Err(EIO);
        }
        self.disk.write_sector(lba, block)
    }

    fn flush(&mut self) -> Result<(), u32> {
        self.disk.flush()
    }
}

#[test]
fn shared_exfat_window_keeps_completed_data_after_partial_device_failure() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    std::thread_local! {
        static ALLOCATED: Cell<bool> = const { Cell::new(false) };
    }
    fn allocate_once(bytes: usize) -> Result<crate::SharedRam, u32> {
        if ALLOCATED.replace(true) {
            return Err(crate::ENOMEM);
        }
        crate::SharedRam::allocate(bytes)
    }

    let (disk, heap) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WriteFailure {
        disk: WritableDisk { sectors: sectors.clone(), flushes_left: Cell::new(64) },
        sector: Some((heap + 5) as u64),
    };
    let capacity = device.capacity();
    let mut upcase = Box::new([0; 65536]);
    let fs = Filesystem::mount(device, 0, capacity, &mut upcase).unwrap();
    let mut nodes = Box::new(ExfatNodes::new());
    let mut export = ExfatExport::new(fs, &mut nodes).with_shared_mappings(allocate_once);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, "é".as_bytes()).unwrap();
    export.retain(file);
    let extent = export.shared_extent(file, true, true).unwrap();
    assert_eq!(export.write(file, 510, b"abcd"), Err(EIO));
    assert_eq!(&sectors.borrow().0[heap + 3][510..], b"ab");
    let mut bytes = [0; 4];
    assert_eq!(export.read(file, 510, &mut bytes), Ok(4));
    assert_eq!(bytes, [0x55, 0x55, 0x77, 0]);
    assert!(export.write_extent(file, 0..u32::MAX).is_err());
    assert_eq!(export.shared_extent(file, false, true), Ok(extent));
    export.release_extent(file).unwrap();
    export.release(file);
}

#[test]
fn shared_exfat_writeback_skips_untouched_pages_and_clips_to_eof() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};
    use dcpu32_os_abi::vm::PAGE_SIZE;

    let (disk, heap) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk { sectors: sectors.clone(), flushes_left: Cell::new(64) };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    let path = "é";
    let mut fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    let root = fs.root();
    let mut entry = fs.lookup(root, path).unwrap();
    let contents = [b'F'; PAGE_SIZE as usize + 3];
    assert_eq!(fs.write_file(root, &mut entry, 0, &contents), Ok(contents.len()));
    assert_eq!(entry.stream.first_cluster, 5);
    let tail = fs.volume.cluster_at(entry.stream, PAGE_SIZE / fs.cluster_size()).unwrap();
    let tail_lba = heap + tail as usize - 2;
    drop(fs);

    let failing = WriteFailure { disk: device(), sector: Some((heap + 3) as u64) };
    let fs = Filesystem::mount(failing, 0, capacity, &mut upcase).unwrap();
    let mut nodes = Box::new(ExfatNodes::new());
    let mut export = ExfatExport::new(fs, &mut nodes).with_shared_mappings(crate::SharedRam::allocate);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, path.as_bytes()).unwrap();
    export.retain(file);
    export.shared_extent(file, true, true).unwrap();
    // Let the cache and disk differ so a skipped write cannot pass the test.
    sectors.borrow_mut().0[tail_lba][..3].fill(0);
    assert_eq!(export.write_extent(file, PAGE_SIZE..2 * PAGE_SIZE), Ok(()));
    assert_eq!(&sectors.borrow().0[tail_lba][..3], b"FFF");
    assert_eq!(export.stat(file).st_size, contents.len() as i64);
    assert_eq!(export.write_extent(file, 2 * PAGE_SIZE..3 * PAGE_SIZE), Ok(()));
    assert_eq!(export.write_extent(file, 0..PAGE_SIZE), Err(EIO));
    export.release_extent(file).unwrap();
    export.release(file);
}

#[test]
fn reserved_exfat_clusters_remain_writable_after_the_volume_fills() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk { sectors: sectors.clone(), flushes_left: Cell::new(64) };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut nodes = Box::new(ExfatNodes::new());
    let fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let name = "é".as_bytes();
    let target = export.walk(root, name).unwrap();
    assert!(export.supports_allocation(target));
    let filler = export.create(root, Create {
        name: b"filler", mode: 0o600, gid: 0, flags: Some(crate::O_RDWR | crate::O_EXCL),
    }).unwrap();
    let end = 1537;
    export.allocate(target, 1024..end).unwrap();
    assert_eq!(export.stat(target).st_size, end as i64);
    let free = export.stat_fs(root).unwrap();
    export.allocate(filler, 0..free.blocks_free * u64::from(free.block_size)).unwrap();
    assert_eq!(export.stat_fs(root).unwrap().blocks_free, 0);

    assert_eq!(export.allocate(target, end..end + u64::from(free.block_size)), Err(crate::ENOSPC));
    assert_eq!(export.stat(target).st_size, end as i64);
    assert_eq!(export.write(target, end - 1, b"Z"), Ok(1));
    drop(export);

    let mut fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    let file = fs.lookup(fs.root(), "é").unwrap();
    let mut data = [0; 1537];
    assert_eq!(fs.read(file, 0, &mut data), Ok(data.len()));
    assert!(data[..512].iter().all(|&byte| byte == 0x55));
    assert_eq!(data[512], 0x77);
    assert!(data[513..1536].iter().all(|&byte| byte == 0));
    assert_eq!(data[1536], b'Z');
}

#[test]
fn grows_a_fragmented_file_zeroes_the_gap_and_reclaims_a_truncated_tail() {
    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let root = fs.root();
    let mut file = fs.lookup(root, "é").unwrap();
    assert_eq!(fs.resize_file(root, &mut file, 1025), Ok(()));
    assert!(fs.cluster_allocated(6).unwrap());
    assert_eq!(file.stream.valid_data_length, 513);
    assert_eq!(fs.write_file(root, &mut file, 1023, b"ABC"), Ok(3));
    assert_eq!(fs.lookup(root, "É"), Ok(file));
    let mut bytes = [0xcc; 514];
    assert_eq!(fs.read(file, 512, &mut bytes), Ok(514));
    assert_eq!(bytes[0], 0x77);
    assert!(bytes[1..511].iter().all(|&byte| byte == 0));
    assert_eq!(&bytes[511..], b"ABC");

    assert_eq!(fs.resize_file(root, &mut file, 2), Ok(()));
    assert_eq!(fs.lookup(root, "é"), Ok(file));
    assert!(fs.cluster_allocated(5).unwrap());
    assert!(!fs.cluster_allocated(6).unwrap());
    assert!(!fs.cluster_allocated(7).unwrap());
    assert_eq!(sectors.borrow().0[0][106] & 2, 0);
    assert_eq!(sectors.borrow().0[0][112], 255);
}

#[test]
fn writes_a_prefix_when_the_last_free_cluster_is_consumed() {
    let (mut disk, heap) = sample();
    disk.0[heap + 1].fill(255);
    disk.0[heap + 1][0] &= !(1 << 4); // Cluster 6 is the only free allocation.
    let disk = WritableDisk {
        sectors: Rc::new(RefCell::new(disk)),
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let root = fs.root();
    let mut entry = fs.lookup(root, "É").unwrap();
    assert_eq!(
        fs.write_file(root, &mut entry, 1023, &[0x55; 1024]),
        Ok(513)
    );
    assert_eq!(entry.stream.data_length, 1536);
    assert_eq!(
        fs.write_file(root, &mut entry, 1536, b"x"),
        Err(crate::ENOSPC)
    );
    assert!(!fs.read_only());
}

#[test]
fn grows_the_root_to_store_a_full_length_name() {
    let (disk, _) = sample();
    let disk = WritableDisk {
        sectors: Rc::new(RefCell::new(disk)),
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let mut root = Entry {
        stream: fs.root(),
        attributes: 0x10,
        offset: 0,
        next_offset: 0,
        name_length: 0,
        timestamps: [0; 17],
        unix: None,
        ctime: None,
    };
    let created = fs
        .create(&mut root, None, &"X".repeat(255), false, false)
        .unwrap();
    assert_eq!(root.stream, fs.root());
    assert_eq!(root.stream.data_length, 1024);
    assert_eq!(fs.lookup(root.stream, &"x".repeat(255)), Ok(created));
}

#[test]
fn deleting_an_empty_directory_releases_hidden_benign_allocation() {
    let (disk, heap) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let mut root = Entry {
        stream: fs.root(),
        attributes: 0x10,
        offset: 0,
        next_offset: 0,
        name_length: 0,
        timestamps: [0; 17],
        unix: None,
        ctime: None,
    };
    let child = fs.create(&mut root, None, "hidden", true, false).unwrap();
    {
        let mut disk = sectors.borrow_mut();
        disk.0[heap + 1][0] |= 1 << 6; // Cluster 8 belongs to the benign primary entry.
        let primary = &mut disk.0[heap + (child.stream.first_cluster - 2) as usize][..32];
        primary[0] = 0xa2;
        primary[4] = 3; // AllocationPossible and NoFatChain.
        put32(primary, 20, 8);
        put64(primary, 24, 512);
    }
    fs.remove(&mut root, None, child, true, false).unwrap();
    assert!(!fs.cluster_allocated(child.stream.first_cluster).unwrap());
    assert!(!fs.cluster_allocated(8).unwrap());
}

#[test]
fn unrecognized_critical_secondary_only_hides_its_own_set() {
    let (mut disk, heap) = sample();
    let raw = &mut disk.0[heap][64..192];
    raw[1] = 3;
    raw[96] = 0xc2;
    let sum = sum16(raw[..2].iter().chain(&raw[4..]).copied());
    put16(raw, 2, sum);
    let disk = WritableDisk {
        sectors: Rc::new(RefCell::new(disk)),
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let mut root = Entry {
        stream: fs.root(),
        attributes: 0x10,
        offset: 0,
        next_offset: 0,
        name_length: 0,
        timestamps: [0; 17],
        unix: None,
        ctime: None,
    };
    assert_eq!(fs.lookup(root.stream, "É"), Err(crate::ENOTSUP));
    assert!(matches!(
        fs.create(&mut root, None, "é", false, false),
        Err(crate::ENOTSUP)
    ));
    let visible = fs.create(&mut root, None, "visible", false, false).unwrap();
    let mut name = [0; 255];
    assert_eq!(fs.next_entry(root.stream, 0, &mut name), Ok(Some(visible)));
}

#[test]
fn interrupted_mutation_keeps_the_volume_dirty_and_refuses_later_writes() {
    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(1),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let root = fs.root();
    let mut file = fs.lookup(root, "é").unwrap();
    assert_eq!(fs.write_file(root, &mut file, 0, b"abc"), Err(EIO));
    assert_ne!(sectors.borrow().0[0][106] & 2, 0);
    assert_eq!(fs.write_file(root, &mut file, 0, b"abc"), Err(EROFS));

    let disk = WritableDisk {
        sectors,
        flushes_left: Cell::new(64),
    };
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    assert!(fs.read_only());
    assert_eq!(fs.lookup(root, "é"), Ok(file));
}

#[test]
fn ninep_session_reads_writes_and_syncs_through_exfat() {
    use crate::{
        ninep::{BootTrees, Client, ExfatExport, ExfatNodes, Session, Walk},
        O_RDWR,
    };

    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let disk = WritableDisk {
        sectors,
        flushes_left: Cell::new(64),
    };
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let filesystem = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let mut spare = [];
    let mut nodes = ExfatNodes::new();
    let tree = BootTrees::with_root(ExfatExport::new(filesystem, &mut nodes), &mut spare);
    let mut server = Session::new(tree, 512);
    let mut frame = [0; 512];
    let mut client = Client::new(&mut frame, |frame: &mut [u8], size| {
        let mut reply = [0; 512];
        let length = server.handle(&frame[..size], &mut reply).map_err(|_| EIO)?;
        frame[..length].copy_from_slice(&reply[..length]);
        Ok(length)
    });
    client.negotiate().unwrap();
    assert_eq!(client.attach(1, b"unprivileged", b""), Err(crate::EACCES));
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    let initial = client.stat_fs(root).unwrap();
    assert_eq!(initial.kind, 0x2011_bab0);
    assert_eq!(initial.block_size, 512);
    assert_eq!(initial.blocks - initial.blocks_free, 5);
    let Walk::Complete { fid, .. } = client.walk(root, &["É".as_bytes()]).unwrap() else {
        panic!("single-component walk did not resolve the file");
    };
    let file = client.open(fid, O_RDWR | 0o04000000).unwrap(); // 9P2000.L O_SYNC
    assert_eq!(client.write(file, 699, b"xy"), Ok(2));
    assert_eq!(client.getattr(fid, 3).unwrap().1.st_size, 701);
    client.sync(file, false).unwrap();
    let mut buffer = [0xcc; 4];
    assert_eq!(client.read(file, 698, &mut buffer), Ok(3));
    assert_eq!(buffer, [0, b'x', b'y', 0xcc]);
    client.clunk(fid).unwrap();
    client.mkdir(root, b"Subdir", 0o755, 0).unwrap();
    let Walk::Complete { fid: directory, .. } = client.walk(root, &[b"SUBDIR"]).unwrap() else {
        panic!("new directory did not resolve");
    };
    let created = client.create(directory, b"file", O_RDWR, 0o644, 0).unwrap();
    assert_eq!(client.write(created, 0, b"new data"), Ok(8));
    client.sync(created, true).unwrap();

    let Walk::Complete { fid: directory, .. } = client.walk(root, &[b"Subdir"]).unwrap() else {
        panic!("new directory did not resolve");
    };
    assert_eq!(
        client.unlink(root, b"Subdir", crate::AT_REMOVEDIR),
        Err(crate::ENOTEMPTY)
    );
    client.unlink(directory, b"file", 0).unwrap();
    assert_eq!(client.getattr(created.fid, 3).unwrap().1.st_nlink, 0);
    let replacement = client.create(directory, b"FILE", O_RDWR, 0o644, 0).unwrap();
    assert_ne!(created.qid.path, replacement.qid.path);
    assert_eq!(client.write(created, 8, b"!"), Ok(1));
    let mut buffer = [0; 9];
    assert_eq!(client.read(created, 0, &mut buffer), Ok(9));
    assert_eq!(&buffer, b"new data!");
    assert_eq!(client.read(replacement, 0, &mut buffer), Ok(0));
    client.clunk(created.fid).unwrap();
    client.clunk(replacement.fid).unwrap();
    assert_eq!(
        client.stat_fs(root).unwrap().blocks_free,
        initial.blocks_free - 1
    );
}

#[test]
fn formats_an_empty_volume_and_leaves_surrounding_sectors_intact() {
    let sectors = Rc::new(RefCell::new(Disk(vec![[0xa5; 512]; 2112])));
    let mut disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(16),
    };
    format(&mut disk, 32, 2048, 0x0123_abcd, "Новый том").unwrap();
    let mut upcase = Box::new([0; 65536]);
    let mut filesystem = Filesystem::mount(disk, 32, 2048, &mut upcase).unwrap();
    assert_eq!(filesystem.geometry().serial, 0x0123_abcd);
    assert!(!filesystem.read_only());
    assert_eq!(
        filesystem.free_clusters().unwrap(),
        filesystem.geometry().cluster_count - (filesystem.geometry().root_cluster - 1)
    );
    assert_eq!(
        filesystem.next_entry(filesystem.root(), 0, &mut [0; 255]),
        Ok(None)
    );

    let sectors = sectors.borrow();
    assert!(sectors.0[..32].iter().all(|block| *block == [0xa5; 512]));
    assert!(sectors.0[2080..].iter().all(|block| *block == [0xa5; 512]));
    if let Some(path) = std::env::var_os("DCPU32_TEST_FORMATTED_IMAGE") {
        let output: Vec<_> = sectors.0[32..2080].iter().flatten().copied().collect();
        std::fs::write(path, output).unwrap();
    }
}

#[test]
fn formats_texfat_with_identical_allocation_pairs_and_empty_root() {
    const START: u64 = 32;
    const BLOCKS: u64 = 2048;
    let sectors = Rc::new(RefCell::new(Disk(vec![[0xa5; 512]; 2112])));
    let mut disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(16),
    };
    format_texfat(&mut disk, START, BLOCKS, 0x0123_abcd, "Новый том").unwrap();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, START, BLOCKS, &mut upcase).unwrap();
    let geometry = fs.geometry();
    assert_eq!(geometry.fat_count, 2);
    assert_eq!(geometry.active_fat, 0);
    assert_eq!(
        fs.free_clusters().unwrap(),
        geometry.cluster_count - geometry.root_cluster
    );
    assert_eq!(fs.next_entry(fs.root(), 0, &mut [0; 255]), Ok(None));

    let sectors = sectors.borrow();
    let start = START as usize;
    let end = (START + BLOCKS) as usize;
    let boot = &sectors.0[start];
    let fat = start + le32_for_test(boot, 80) as usize;
    let fat_len = le32_for_test(boot, 84) as usize;
    assert_eq!(
        sectors.0[fat..fat + fat_len],
        sectors.0[fat + fat_len..fat + 2 * fat_len]
    );
    // Both bitmaps fit in a single cluster at this volume size.
    let heap = start + le32_for_test(boot, 88) as usize;
    let cluster_len = 1 << boot[109];
    assert_eq!(
        sectors.0[heap..heap + cluster_len],
        sectors.0[heap + cluster_len..heap + 2 * cluster_len]
    );
    assert!(sectors.0[..start].iter().all(|block| *block == [0xa5; 512]));
    assert!(sectors.0[end..].iter().all(|block| *block == [0xa5; 512]));
}

#[test]
fn volume_label_changes_preserve_the_active_pair_and_allocation() {
    for texfat in [false, true] {
        let sectors = Rc::new(RefCell::new(Disk(vec![[0; 512]; 2048])));
        let device = |flushes| WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device(0).capacity();
        let options = FormatOptions {
            texfat,
            ..FormatOptions::default()
        };
        format_with_options(&mut device(16), 0, capacity, 17, "", options).unwrap();
        if texfat {
            sectors.borrow_mut().0[0][106] = 1;
        }
        let original = sectors.borrow().0.clone();
        let mut upcase = Box::new([0; 65536]);
        {
            let mut fs = Filesystem::mount(device(16), 0, capacity, &mut upcase).unwrap();
            assert_eq!(fs.volume_label(), Ok([0; 11]));
            assert_eq!(fs.set_volume_label("bad/name"), Err(crate::EINVAL));
            assert_eq!(sectors.borrow().0, original);
            assert_eq!(fs.set_volume_label("Диск😀"), Ok(true));
            let written = sectors.borrow().0.clone();
            let expected: Vec<_> = "Диск😀".encode_utf16().collect();
            let units = fs.volume_label().unwrap();
            assert_eq!(&units[..expected.len()], expected.as_slice());
            assert_eq!(fs.set_volume_label("Диск😀"), Ok(false));
            assert_eq!(sectors.borrow().0, written);
        }
        let changed = sectors
            .borrow()
            .0
            .iter()
            .zip(&original)
            .filter(|(a, b)| *a != *b)
            .count();
        assert_eq!(changed, 1);
        assert_eq!(sectors.borrow().0[0], original[0]);

        let mut fs = Filesystem::mount(device(1), 0, capacity, &mut upcase).unwrap();
        assert_eq!(fs.set_volume_label(""), Err(EIO));
        let mut remount = Filesystem::mount(device(16), 0, capacity, &mut upcase).unwrap();
        assert_eq!(remount.geometry().flags & 3, u16::from(texfat) | 2);
        assert_eq!(remount.volume_label(), Ok([0; 11]));
        assert_eq!(remount.set_volume_label("refused"), Err(EROFS));
    }
}

#[test]
fn adding_a_label_keeps_the_end_marker_before_stale_entries_even_on_failure() {
    let (mut disk, heap) = sample();
    disk.0[heap][192] = 0x85; // Unreachable bytes after the end marker at 160.
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(device(1), 0, capacity, &mut upcase).unwrap();
    assert_eq!(fs.set_volume_label("label"), Err(EIO));
    assert_eq!(sectors.borrow().0[heap][160], 0);
    assert_eq!(sectors.borrow().0[heap][192], 0);
    assert_eq!(sectors.borrow().0[0][106] & 2, 2);
    assert_eq!(fs.volume_label(), Ok([0; 11]));
}

#[test]
fn formats_all_supported_logical_sector_sizes_in_aligned_extents() {
    const START: u64 = 32;
    const BLOCKS: u64 = 2048;
    for texfat in [false, true] {
        for sector_size in [512u32, 1024, 2048, 4096] {
            let sectors = Rc::new(RefCell::new(Disk(vec![[0xa5; 512]; 2112])));
            let mut disk = WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(16),
            };
            if sector_size > 512 {
                assert_eq!(
                    format_with_sector_size(
                        &mut disk,
                        START + 1,
                        BLOCKS,
                        1,
                        "",
                        sector_size,
                        texfat
                    ),
                    Err(crate::EINVAL)
                );
                assert_eq!(
                    format_with_sector_size(
                        &mut disk,
                        START,
                        BLOCKS - 1,
                        1,
                        "",
                        sector_size,
                        texfat
                    ),
                    Err(crate::EINVAL)
                );
                assert!(sectors.borrow().0.iter().all(|block| *block == [0xa5; 512]));
            }
            format_with_sector_size(&mut disk, START, BLOCKS, 1, "Том", sector_size, texfat)
                .unwrap();
            let mut upcase = Box::new([0; 65536]);
            let mut fs = Filesystem::mount(disk, START, BLOCKS, &mut upcase).unwrap();
            assert_eq!(1 << fs.geometry().sector_shift, sector_size);
            assert_eq!(fs.geometry().fat_count, 1 + u8::from(texfat));
            assert_eq!(fs.cluster_size(), 4096);
            assert_eq!(fs.next_entry(fs.root(), 0, &mut [0; 255]), Ok(None));

            let sectors = sectors.borrow();
            let start = START as usize;
            let end = start + BLOCKS as usize;
            let region = (12 * sector_size / 512) as usize;
            assert_eq!(
                sectors.0[start..start + region],
                sectors.0[start + region..start + 2 * region]
            );
            assert_eq!(
                le32_for_test(&sectors.0[start], 64),
                (START * 512 / u64::from(sector_size)) as u32
            );
            assert!(sectors.0[..start].iter().all(|block| *block == [0xa5; 512]));
            assert!(sectors.0[end..].iter().all(|block| *block == [0xa5; 512]));
        }
    }
}

#[test]
fn formats_custom_cluster_sizes_and_rejects_unusable_geometry_before_writing() {
    const BLOCKS: u64 = 2048;
    for texfat in [false, true] {
        let sectors = Rc::new(RefCell::new(Disk(vec![[0xa5; 512]; BLOCKS as usize])));
        let device = || WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(16),
        };
        for (sector_size, cluster_size, error) in [
            (4096, 512, crate::EINVAL),
            (512, 1536, crate::EINVAL),
            (512, 64 * 1024 * 1024, crate::EINVAL),
            (512, 32 * 1024 * 1024, crate::ENOSPC),
        ] {
            let options = FormatOptions {
                sector_size,
                cluster_size: Some(cluster_size),
                texfat,
            };
            assert_eq!(
                format_with_options(&mut device(), 0, BLOCKS, 1, "", options),
                Err(error)
            );
            assert!(sectors.borrow().0.iter().all(|block| *block == [0xa5; 512]));
        }
        for (sector_size, cluster_size) in [(512, 512), (4096, 16384)] {
            let options = FormatOptions {
                sector_size,
                cluster_size: Some(cluster_size),
                texfat,
            };
            format_with_options(&mut device(), 0, BLOCKS, 1, "", options).unwrap();
            let mut upcase = Box::new([0; 65536]);
            let mut fs = Filesystem::mount(device(), 0, BLOCKS, &mut upcase).unwrap();
            assert_eq!(fs.cluster_size(), cluster_size);
            assert_eq!(1 << fs.geometry().sector_shift, sector_size);
            assert_eq!(
                fs.root().data_length,
                u64::from(cluster_size) * (1 + u64::from(texfat))
            );
            assert_eq!(fs.next_entry(fs.root(), 0, &mut [0; 255]), Ok(None));
        }
    }
}

#[test]
fn restores_primary_boot_and_preserves_dirty_state_and_files() {
    let (disk, heap) = sample();
    let original_root = disk.0[heap];
    let sectors = Rc::new(RefCell::new(disk));
    let mut disk = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(16),
    };
    let blocks = disk.capacity();
    assert_eq!(restore_primary_boot(&mut disk, 0, blocks), Ok(false));
    sectors.borrow_mut().0[2][42] ^= 1;
    assert!(Volume::probe(&mut disk, 0, blocks).unwrap().from_backup);
    assert_eq!(restore_primary_boot(&mut disk, 0, blocks), Ok(true));
    let geometry = Volume::probe(&mut disk, 0, blocks).unwrap();
    assert!(!geometry.from_backup);
    assert_ne!(geometry.flags & 2, 0);
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, blocks, &mut upcase).unwrap();
    assert!(fs.read_only());
    assert_eq!(fs.lookup(fs.root(), "é").unwrap().stream.data_length, 600);
    assert_eq!(sectors.borrow().0[heap], original_root);
}

#[test]
fn gpt_repair_can_resume_in_either_direction_after_each_flush_failure() {
    use crate::block::partition::{
        repair_gpt, restore_primary_gpt, GptRepair, SinglePartition, TableKind,
    };

    let partition = SinglePartition::new(TableKind::Gpt, 2048, 4096).unwrap();
    let sectors = Rc::new(RefCell::new(Disk(vec![
        [0; 512];
        partition.image_blocks() as usize
    ])));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    partition.write(&mut device(16), [1; 16], [2; 16]).unwrap();
    use crate::block::partition::named_gpt;
    let found = named_gpt(&mut device(0), 4096, "exFAT").unwrap();
    assert_eq!((found.start, found.blocks, found.recovered), (partition.start(), 2048, false));
    assert_eq!(named_gpt(&mut device(0), 4096, "ex"), Err(crate::ENODEV));
    assert!(named_gpt(&mut device(0), 512, "exFAT").is_err());
    let expected = sectors.borrow().0.clone();
    let mut damaged = expected.clone();
    damaged[8][16] ^= 1;
    damaged[16][15] ^= 1;
    for flushes in 0..3 {
        sectors.borrow_mut().0.clone_from(&damaged);
        assert_eq!(restore_primary_gpt(&mut device(flushes)), Err(EIO));
        assert_eq!(sectors.borrow().0[..8], damaged[..8]);
        assert_eq!(sectors.borrow().0[48..], damaged[48..]);
        assert_eq!(restore_primary_gpt(&mut device(3)), Ok(flushes < 2));
        assert_eq!(sectors.borrow().0, expected);
    }
    assert_eq!(restore_primary_gpt(&mut device(0)), Ok(false));

    let last_header = expected.len() - 8;
    let last_table = last_header - 32;
    let mut damaged = expected.clone();
    damaged[last_header][16] ^= 1;
    sectors.borrow_mut().0.clone_from(&damaged);
    assert!(named_gpt(&mut device(0), 4096, "exFAT").is_err());
    assert_eq!(sectors.borrow().0, damaged);
    damaged[last_table][15] ^= 1;
    for flushes in 0..3 {
        sectors.borrow_mut().0.clone_from(&damaged);
        assert_eq!(repair_gpt(&mut device(flushes), false), Err(EIO));
        assert_eq!(sectors.borrow().0[..last_table], damaged[..last_table]);
        let outcome = if flushes < 2 {
            GptRepair::Backup
        } else {
            GptRepair::None
        };
        assert_eq!(repair_gpt(&mut device(3), false), Ok(outcome));
        assert_eq!(sectors.borrow().0, expected);
    }
}

#[test]
fn restores_a_bad_or_stale_backup_without_changing_the_primary() {
    let sectors = Rc::new(RefCell::new(Disk(vec![[0; 512]; 2048])));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let blocks = device(0).capacity();
    format_texfat(&mut device(16), 0, blocks, 42, "").unwrap();
    {
        let mut disk = sectors.borrow_mut();
        disk.0[0][106] = 1;
        disk.0[14][42] ^= 1;
    }
    let damaged = sectors.borrow().0.clone();
    for flushes in 0..3 {
        sectors.borrow_mut().0.clone_from(&damaged);
        assert_eq!(repair_disk_boot(&mut device(flushes)), Err(EIO));
        {
            let disk = sectors.borrow();
            assert_eq!(disk.0[..12], damaged[..12]);
            assert_eq!(disk.0[24..], damaged[24..]);
        }
        let expected = if flushes == 2 {
            BootRepair::None
        } else {
            BootRepair::Backup
        };
        assert_eq!(repair_disk_boot(&mut device(3)), Ok(expected));
    }
    let repaired = sectors.borrow().0.clone();
    assert_eq!(repaired[..12], damaged[..12]);
    assert_eq!(repaired[24..], damaged[24..]);
    assert_eq!(repaired[12][106], 0);
    assert_eq!(repaired[12][112], 255);
    assert_eq!(repaired[13..24], repaired[1..12]);
    assert_eq!(repair_disk_boot(&mut device(0)), Ok(BootRepair::None));
    assert_eq!(sectors.borrow().0, repaired);

    // A checksum-valid backup for a different volume is still stale.
    {
        let mut disk = sectors.borrow_mut();
        disk.0[0][100] ^= 1;
        seal_boot(&mut disk, 1);
        disk.0[..12].copy_from_slice(&repaired[..12]);
    }
    assert_eq!(repair_disk_boot(&mut device(3)), Ok(BootRepair::Backup));
    assert_eq!(sectors.borrow().0, repaired);
}

#[test]
fn hard_links_share_an_inode_after_remount_and_reuse_of_the_original_slot() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};
    use crate::O_RDWR;

    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(256),
    };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut nodes = ExfatNodes::new();
    let original = "é".as_bytes();
    let inode = {
        let fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, original).unwrap();
        export.retain(file);
        let inode = export.qid(file);
        export.link(root, file, b"alias").unwrap();
        let alias = export.walk(root, b"alias").unwrap();
        assert_eq!(export.qid(alias), inode);
        export
            .setattr(
                alias,
                crate::ninep::SetAttributes {
                    mode: Some(0),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(export.stat(file).st_mode & 0o7777, 0);
        export.unlink(root, original, false).unwrap();
        assert_eq!(export.stat(file).st_nlink, 1);
        export.release(file);
        inode
    };

    let clean = |upcase: &mut UpcaseTable| {
        let volume = Volume::mount(device(), 0, capacity).unwrap();
        repair_clean(
            volume,
            upcase,
            &mut [0; 256],
            &mut [RepairCursor::new(); 4],
            &mut [RepairLink::default(); 4],
        )
    };
    let valid = sectors.borrow().0.clone();
    {
        let mut fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
        let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap().stream;
        let name = std::format!("{:016X}", inode.path);
        let backing = fs.lookup(store, &name).unwrap();
        let mut damaged = backing;
        damaged.unix.as_mut().unwrap().links = Links::Backing(2);
        super::mutation::store_entry_records(&mut fs.volume, store, backing, damaged).unwrap();
    }
    sectors.borrow_mut().0[0][106] |= 2;
    let damaged = sectors.borrow().0.clone();
    assert_eq!(clean(&mut upcase), Err(EIO));
    assert_eq!(sectors.borrow().0, damaged);
    let volume = Volume::mount(device(), 0, capacity).unwrap();
    assert_eq!(
        repair_links(
            volume,
            &mut upcase,
            &mut [0; 256],
            &mut [RepairCursor::new(); 4],
            &mut [RepairLink::default(); 4],
        ),
        Ok(1)
    );
    assert_eq!(clean(&mut upcase), Ok(true));
    let mut valid = valid;
    valid[0][112] = sectors.borrow().0[0][112];
    assert_eq!(sectors.borrow().0, valid);

    let fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    assert_eq!(export.walk(root, b"$dcpu32.links"), Err(crate::ENOENT));
    let replacement = export
        .create(
            root,
            crate::ninep::Create {
                name: original,
                flags: Some(O_RDWR),
                mode: 0o755,
                gid: 0,
            },
        )
        .unwrap();
    assert_ne!(export.qid(replacement), inode);
    let alias = export.walk(root, b"alias").unwrap();
    export.retain(alias);
    assert_eq!(export.qid(alias), inode);
    assert_eq!(export.stat(alias).st_nlink, 1);
    assert_eq!(export.stat(alias).st_mode & 0o7777, 0);
    export
        .setattr(
            alias,
            crate::ninep::SetAttributes {
                mode: Some(0o6750),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(export.stat(alias).st_mode & 0o7777, 0o6750);
    assert_eq!(export.write(alias, 0, b"last reference"), Ok(14));
    assert_eq!(export.stat(alias).st_mode & 0o7777, 0o750);
    export.unlink(root, b"alias", false).unwrap();
    assert_eq!(export.stat(alias).st_nlink, 0);
    let mut bytes = [0; 14];
    assert_eq!(export.read(alias, 0, &mut bytes), Ok(bytes.len()));
    assert_eq!(&bytes, b"last reference");
    export.release(alias);
}

#[test]
fn promoting_a_large_file_only_allocates_directory_space() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let (disk, _) = sample();
    let device = WritableDisk {
        sectors: Rc::new(RefCell::new(disk)),
        flushes_left: Cell::new(256),
    };
    let capacity = device.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut nodes = ExfatNodes::new();
    let fs = Filesystem::mount(device, 0, capacity, &mut upcase).unwrap();
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, "é".as_bytes()).unwrap();
    export.retain(file);
    let stats = export.stat_fs(root).unwrap();
    let length = (stats.blocks_free - 2) * u64::from(stats.block_size);
    export
        .setattr(
            file,
            crate::ninep::SetAttributes {
                size: Some(length),
                ..Default::default()
            },
            Some(true),
        )
        .unwrap();
    assert!(export.stat_fs(root).unwrap().blocks_free <= 4);
    export.link(root, file, b"alias").unwrap();
    let alias = export.walk(root, b"alias").unwrap();
    assert_eq!(export.stat(alias).st_size, length as i64);
    export.release(file);
}

#[test]
fn interrupted_hard_link_leaves_the_volume_dirty_and_read_only() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut nodes = ExfatNodes::new();
    {
        let fs = Filesystem::mount(device(11), 0, capacity, &mut upcase).unwrap();
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        export.retain(file);
        assert_eq!(export.link(root, file, b"alias"), Err(EIO));
        assert_eq!(export.link(root, file, b"another"), Err(EROFS));
        export.release(file);
    }
    assert_ne!(sectors.borrow().0[0][106] & 2, 0);
    let fs = Filesystem::mount(device(64), 0, capacity, &mut upcase).unwrap();
    assert!(fs.read_only());
}

#[test]
fn repairs_missing_bitmap_bits_and_preserves_unclaimed_allocations() {
    let (mut disk, heap) = sample();
    // Clear the Upcase Table and last extent of é. Keep an unrelated occupied bit.
    disk.0[heap + 1][0] = 0b0001_1011;
    disk.0[0][106] |= 2;
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(32),
    };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    assert!(Filesystem::mount(device(), 0, capacity, &mut upcase).is_err());
    let volume = Volume::mount(device(), 0, capacity).unwrap();
    let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
    let mut stack = [RepairCursor::default(); 4];
    assert_eq!(
        repair_allocation_bitmap(volume, &mut upcase, &mut claimed, &mut stack),
        Ok(2)
    );
    let mut fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    assert!(fs.read_only());
    assert!(fs.cluster_allocated(4).unwrap());
    assert!(fs.cluster_allocated(6).unwrap());
    assert!(fs.cluster_allocated(7).unwrap());
    let entry = fs.lookup(fs.root(), "é").unwrap();
    assert_eq!(fs.read(entry, 512, &mut [0; 1]), Ok(1));
}

fn texfat_sample(active: usize) -> (Disk, usize, usize) {
    let (mut disk, old_heap) = sample();
    let fat_blocks = old_heap - 24;
    let heap = old_heap + fat_blocks;
    let length = disk.0.len() + fat_blocks;
    disk.0
        .splice(old_heap..old_heap, vec![[0; 512]; fat_blocks]);
    put64(&mut disk.0[0], 72, length as u64);
    put32(&mut disk.0[0], 88, heap as u32);
    disk.0[0][110] = 2;
    seal_boot(&mut disk, 1);
    disk.0[0][106] = active as u8 | 2;

    put32(&mut disk.0[24], 6 * 4, u32::MAX);
    if active == 1 {
        disk.0.copy_within(24..old_heap, old_heap);
        disk.0[24..old_heap].fill([0xff; 512]);
    }
    let root = &mut disk.0[heap];
    root.copy_within(64..160, 96);
    root.copy_within(..32, 64);
    root[65] = 1;
    put32(root, 84, 6);
    // Both bitmaps are allocated. Cluster 8 has no directory owner, and
    // cluster 7 (the second cluster of é) has lost its allocated bit.
    let bitmap_blocks = [heap + 1, heap + 4];
    disk.0[bitmap_blocks[active]][0] = 0b0101_1111;
    disk.0[bitmap_blocks[active ^ 1]].fill(0xff);
    (disk, heap, fat_blocks)
}

#[test]
fn texfat_boot_repair_keeps_the_current_selector_across_a_retry() {
    let (mut disk, _, _) = texfat_sample(1);
    assert_eq!(disk.0[0][106] & 1, 1);
    assert_eq!(disk.0[12][106] & 1, 0);
    disk.0[2][42] ^= 1;
    let damaged = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let blocks = device(0).capacity();
    assert!(Volume::probe(&mut device(0), 0, blocks).is_err());

    sectors.borrow_mut().0[0][100] ^= 1;
    let ambiguous = sectors.borrow().0.clone();
    assert_eq!(
        restore_primary_boot(&mut device(2), 0, blocks),
        Err(crate::EINVAL)
    );
    assert_eq!(sectors.borrow().0, ambiguous);
    sectors.borrow_mut().0[0] = damaged[0];

    assert_eq!(restore_primary_boot(&mut device(0), 0, blocks), Err(EIO));
    assert_eq!(sectors.borrow().0[0][106] & 3, 3);
    assert_eq!(sectors.borrow().0[1..], damaged[1..]);
    assert_eq!(restore_primary_boot(&mut device(2), 0, blocks), Ok(true));
    assert_eq!(restore_primary_boot(&mut device(0), 0, blocks), Ok(false));
    let geometry = Volume::probe(&mut device(0), 0, blocks).unwrap();
    assert_eq!(geometry.active_fat, 1);
    assert_eq!(geometry.flags & 2, 2);
    assert_eq!(sectors.borrow().0[12..], damaged[12..]);
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(device(0), 0, blocks, &mut upcase).unwrap();
    let file = fs.lookup(fs.root(), "é").unwrap();
    let mut data = [0];
    assert_eq!(fs.read(file, 512, &mut data), Ok(1));
    assert_eq!(data, [0x77]);
}

#[test]
fn restores_a_missing_texfat_boot_sector_only_when_both_pairs_agree() {
    let sectors = Rc::new(RefCell::new(Disk(vec![[0; 512]; 2048])));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let blocks = device(0).capacity();
    format_texfat(&mut device(16), 0, blocks, 42, "").unwrap();
    let formatted = sectors.borrow().0.clone();
    let fat = le32_for_test(&formatted[0], 80) as usize;
    let fat_blocks = le32_for_test(&formatted[0], 84) as usize;
    let heap = le32_for_test(&formatted[0], 88) as usize;
    let cluster_blocks = 1 << formatted[0][109];
    sectors.borrow_mut().0[0].fill(0);
    sectors.borrow_mut().0[2][42] ^= 1;
    assert!(Volume::probe(&mut device(0), 0, blocks).is_err());

    for sector in [fat + fat_blocks, heap + cluster_blocks] {
        sectors.borrow_mut().0[sector][0] ^= 1;
        let inconsistent = sectors.borrow().0.clone();
        assert_eq!(
            restore_primary_boot(&mut device(2), 0, blocks),
            Err(crate::EINVAL)
        );
        assert_eq!(sectors.borrow().0, inconsistent);
        sectors.borrow_mut().0[sector] = formatted[sector];
    }
    assert_eq!(restore_primary_boot(&mut device(0), 0, blocks), Err(EIO));
    assert_eq!(sectors.borrow().0[0], [0; 512]);
    assert_eq!(restore_primary_boot(&mut device(2), 0, blocks), Ok(true));
    let geometry = Volume::probe(&mut device(0), 0, blocks).unwrap();
    assert_eq!(geometry.active_fat, 0);
    assert_eq!(geometry.flags & 2, 2);
    assert_eq!(geometry.serial, 42);
    assert_eq!(sectors.borrow().0[1..], formatted[1..]);
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(device(0), 0, blocks, &mut upcase).unwrap();
    assert_eq!(fs.next_entry(fs.root(), 0, &mut [0; 255]), Ok(None));
}

#[test]
fn texfat_bitmap_repair_publishes_only_after_the_new_pair_is_flushed() {
    for active in 0..=1 {
        let (mut disk, heap, fat_blocks) = texfat_sample(active);
        let active_fat = 24 + active * fat_blocks;
        let inactive_fat = 24 + (active ^ 1) * fat_blocks;
        let bitmap_entry = [3, 6][active ^ 1] * 4;
        put32(&mut disk.0[active_fat], bitmap_entry, 0);
        let before = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = |flushes| WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device(0).capacity();
        let mut upcase = Box::new([0; 65536]);
        let repair = |flushes, upcase: &mut UpcaseTable| {
            let volume = Volume::mount(device(flushes), 0, capacity).unwrap();
            let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
            repair_allocation_bitmap(
                volume,
                upcase,
                &mut claimed,
                &mut [RepairCursor::default(); 4],
            )
        };
        let bitmap_blocks = [heap + 1, heap + 4];
        assert_eq!(repair(0, &mut upcase), Err(EIO));
        {
            let disk = &sectors.borrow().0;
            assert_eq!(disk[0], before[0]);
            assert_eq!(
                disk[active_fat..active_fat + fat_blocks],
                before[active_fat..active_fat + fat_blocks],
            );
            assert_eq!(disk[bitmap_blocks[active]], before[bitmap_blocks[active]]);
            assert_eq!(disk[bitmap_blocks[active ^ 1]][0], 0b0111_1111);
        }
        assert_eq!(repair(2, &mut upcase), Ok(1));
        assert_eq!(repair(0, &mut upcase), Ok(0));
        let disk = sectors.borrow().0.clone();
        assert_eq!(disk[0][106], (active ^ 1) as u8 | 2);
        let mut expected_fat = before[active_fat..active_fat + fat_blocks].to_vec();
        put32(&mut expected_fat[0], bitmap_entry, u32::MAX);
        assert_eq!(disk[inactive_fat..inactive_fat + fat_blocks], expected_fat,);
        for sector in 1..disk.len() {
            if !(inactive_fat..inactive_fat + fat_blocks).contains(&sector)
                && sector != bitmap_blocks[active ^ 1]
            {
                assert_eq!(disk[sector], before[sector], "sector {sector}");
            }
        }
        let mut fs = Filesystem::mount(Disk(disk), 0, capacity, &mut upcase).unwrap();
        assert!(fs.read_only());
        assert!(fs.cluster_allocated(7).unwrap());
        assert!(fs.cluster_allocated(8).unwrap());
        let entry = fs.lookup(fs.root(), "é").unwrap();
        let mut byte = [0];
        assert_eq!(fs.read(entry, 512, &mut byte), Ok(1));
        assert_eq!(byte, [0x77]);
    }
}

#[test]
fn texfat_bitmap_repair_can_retry_a_chain_described_by_the_other_fat() {
    for tail in [128, 256] {
        exercise_texfat_bitmap_retry(tail);
    }
}

fn exercise_texfat_bitmap_retry(tail: usize) {
    let (old, old_heap, old_fat_blocks) = texfat_sample(0);
    let clusters = 4097u32;
    let fat_blocks = (clusters as usize + 2).div_ceil(128);
    let inactive_fat = 24 + fat_blocks;
    let heap = inactive_fat + fat_blocks;
    let length = heap + clusters as usize;
    let mut disk = Disk(vec![[0; 512]; length]);
    disk.0[..24 + old_fat_blocks].copy_from_slice(&old.0[..24 + old_fat_blocks]);
    disk.0[heap..heap + old.0.len() - old_heap].copy_from_slice(&old.0[old_heap..]);
    put64(&mut disk.0[0], 72, length as u64);
    put32(&mut disk.0[0], 84, fat_blocks as u32);
    put32(&mut disk.0[0], 88, heap as u32);
    put32(&mut disk.0[0], 92, clusters);
    seal_boot(&mut disk, 1);
    disk.0[0][106] |= 8;

    put64(&mut disk.0[heap], 24, u64::from(clusters.div_ceil(8)));
    put64(&mut disk.0[heap], 88, u64::from(clusters.div_ceil(8)));
    put32(&mut disk.0[heap], 84, 127);
    put32(&mut disk.0[24], 3 * 4, 12);
    put32(&mut disk.0[24], 12 * 4, u32::MAX);
    // Destination FAT entries straddle two sectors. Copying the first and
    // failing the second must leave enough information for the next scan.
    put32(&mut disk.0[inactive_fat], 127 * 4, tail as u32);
    put32(&mut disk.0[inactive_fat + tail / 128], 0, u32::MAX);
    for allocated in [12, 127, tail] {
        let bit = allocated - 2;
        disk.0[heap + 1][bit / 8] |= 1 << (bit % 8);
    }
    disk.0[heap + 10][0] = 1; // Preserve an occupied bit in the second bitmap cluster.
    let before = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let repair = |sector, scratch_maps| {
        let device = WriteFailure {
            disk: WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(3),
            },
            sector,
        };
        let capacity = device.capacity();
        let volume = Volume::mount(device, 0, capacity).unwrap();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = vec![0; scratch_maps * clusters.div_ceil(8) as usize];
        repair_allocation_bitmap(
            volume,
            &mut upcase,
            &mut claimed,
            &mut [RepairCursor::default(); 4],
        )
    };
    if tail != 128 {
        assert_eq!(repair(None, 1), Err(crate::ENOMEM));
        assert_eq!(sectors.borrow().0, before);
    }
    assert_eq!(repair(Some(inactive_fat as u64 + 1), 2), Err(EIO));
    {
        let disk = &sectors.borrow().0;
        let mut boot = before[0];
        boot[106] &= !8;
        assert_eq!(disk[0], boot);
        assert_eq!(disk[1..inactive_fat], before[1..inactive_fat]);
        assert_eq!(le32_for_test(&disk[inactive_fat], 3 * 4), 12);
        assert_eq!(le32_for_test(&disk[inactive_fat], 127 * 4), tail as u32);
        assert_eq!(le32_for_test(&disk[inactive_fat + tail / 128], 0), u32::MAX);
    }
    assert_eq!(repair(None, 2), Ok(1));
    assert_eq!(repair(None, 2), Ok(0));
    let disk = Disk(sectors.borrow().0.clone());
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    assert_eq!(fs.geometry().active_fat, 1);
    assert_eq!(fs.cluster_allocated(7), Ok(true));
    assert_eq!(fs.cluster_allocated(clusters + 1), Ok(true));
}

#[test]
fn texfat_bitmap_repair_rejects_an_inactive_bitmap_overlapping_a_file() {
    let (mut disk, heap, _) = texfat_sample(0);
    put32(&mut disk.0[heap], 84, 7);
    disk.0[heap + 1][0] |= 1 << 5;
    disk.0[heap + 1][0] &= !(1 << 2);
    let before = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(2),
    };
    let capacity = device.capacity();
    let volume = Volume::mount(device, 0, capacity).unwrap();
    let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
    let mut upcase = Box::new([0; 65536]);
    assert_eq!(
        repair_allocation_bitmap(
            volume,
            &mut upcase,
            &mut claimed,
            &mut [RepairCursor::default(); 4]
        ),
        Err(EIO)
    );
    assert_eq!(sectors.borrow().0, before);
}

fn seal_primary_set(set: &mut [u8]) {
    let checksum = sum16(set[..2].iter().chain(&set[4..]).copied());
    put16(set, 2, checksum);
}

#[test]
fn texfat_bitmap_repair_validates_and_preserves_benign_record_sets() {
    for invalid in 0..=2 {
        let (mut disk, heap, _) = texfat_sample(0);
        let root = &mut disk.0[heap];
        root.copy_within(96..192, 192);
        root[96..192].fill(0);
        root[96] = 0xa1; // Padding with no associated allocation.
        seal_primary_set(&mut root[96..128]);
        let set = &mut root[128..192];
        set[..2].copy_from_slice(&[0xa2, 1]);
        set[4] = 3;
        put32(set, 20, 8);
        put64(set, 24, 512);
        set[32..34].copy_from_slice(&[0xe1, 3]);
        put32(set, 52, 9);
        put64(set, 56, 512);
        seal_primary_set(set);
        if invalid == 1 {
            set[2] ^= 1;
        }
        if invalid != 2 {
            disk.0[heap + 1][0] |= 1 << 7;
        }
        disk.0[heap + 6].fill(0x18);
        disk.0[heap + 7].fill(0x19);
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(2),
        };
        let capacity = device.capacity();
        let volume = Volume::mount(device, 0, capacity).unwrap();
        let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
        let mut upcase = Box::new([0; 65536]);
        let result = repair_allocation_bitmap(
            volume,
            &mut upcase,
            &mut claimed,
            &mut [RepairCursor::default(); 4],
        );
        let disk = &sectors.borrow().0;
        if invalid == 0 {
            assert_eq!(result, Ok(1));
            assert_eq!(disk[heap], original[heap]);
            assert_eq!(disk[heap + 4][0], 0xff);
            assert_eq!(disk[heap + 6..heap + 8], original[heap + 6..heap + 8]);
        } else {
            assert_eq!(result, Err(EIO));
            assert_eq!(*disk, original);
        }
    }
}

fn repair_texfat_metadata(sectors: &Rc<RefCell<Disk>>, flushes: usize) -> Result<usize, u32> {
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device.capacity();
    let volume = Volume::mount(device, 0, capacity).unwrap();
    let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
    let mut upcase = Box::new([0; 65536]);
    repair_metadata(
        volume,
        &mut upcase,
        &mut claimed,
        &mut [RepairCursor::default(); 4],
        &mut [RepairEdit::default(); 4],
    )
}

#[test]
fn texfat_metadata_repair_terminates_the_chain_in_the_new_pair() {
    for active in 0..=1 {
        let (mut disk, heap, fat_blocks) = texfat_sample(active);
        let active_fat = 24 + active * fat_blocks;
        let inactive_fat = 24 + (active ^ 1) * fat_blocks;
        let active_bitmap = [heap + 1, heap + 4][active];
        let inactive_bitmap = [heap + 1, heap + 4][active ^ 1];
        disk.0[active_bitmap][0] |= 1 << 5;
        put32(&mut disk.0[active_fat], 7 * 4, 4);
        let before = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));

        assert_eq!(repair_texfat_metadata(&sectors, 0), Err(EIO));
        assert_eq!(sectors.borrow().0[0], before[0]);
        assert_eq!(repair_texfat_metadata(&sectors, 2), Ok(1));
        assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));

        let disk = sectors.borrow().0.clone();
        let mut expected = before;
        expected.copy_within(active_fat..active_fat + fat_blocks, inactive_fat);
        put32(&mut expected[inactive_fat], 7 * 4, u32::MAX);
        let bitmap_length = le32_for_test(&disk[heap], 24) as usize;
        expected[inactive_bitmap] = expected[active_bitmap];
        expected[inactive_bitmap][bitmap_length..].fill(0xff);
        expected[0][106] ^= 1;
        assert_eq!(disk, expected);

        let disk = Disk(disk);
        let capacity = disk.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let file = fs.lookup(fs.root(), "é").unwrap();
        let mut byte = [0];
        assert_eq!(fs.read(file, 512, &mut byte), Ok(1));
        assert_eq!(byte, [0x77]);
    }
}

#[test]
fn texfat_name_hash_repair_copies_both_directory_clusters_before_publication() {
    let (mut disk, heap, fat_blocks) = texfat_sample(0);
    let mut file: [u8; 96] = disk.0[heap][96..192].try_into().unwrap();
    file[36] ^= 1;
    let damaged = file;
    for entry in disk.0[heap][96..].chunks_exact_mut(32) {
        entry.fill(0);
        entry[0] = 1;
    }
    // The primary record is the last entry of cluster 9. Stream and name
    // records continue in cluster 10, so the repair needs two copies.
    for entry in disk.0[heap + 7][..480].chunks_exact_mut(32) {
        entry[0] = 1;
    }
    disk.0[heap + 7][480..].copy_from_slice(&damaged[..32]);
    disk.0[heap + 8][..64].copy_from_slice(&damaged[32..]);
    put32(&mut disk.0[24], 2 * 4, 9);
    put32(&mut disk.0[24], 9 * 4, 10);
    put32(&mut disk.0[24], 10 * 4, u32::MAX);
    put32(&mut disk.0[24], 11 * 4, super::volume::BAD_CLUSTER);
    disk.0[heap + 1][0] |= (1 << 5) | (1 << 7);
    disk.0[heap + 1][1] |= 1;
    let before = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));

    for (sector, offset) in [(heap + 7, 0), (heap + 8, 64)] {
        {
            let mut disk = sectors.borrow_mut();
            let padding = &mut disk.0[sector][offset..offset + 32];
            padding[0] = 0xa1;
            seal_primary_set(padding);
        }
        let padded = sectors.borrow().0.clone();
        assert_eq!(repair_texfat_metadata(&sectors, 2), Err(crate::ENOTSUP));
        assert_eq!(sectors.borrow().0, padded);
        sectors.borrow_mut().0[sector] = before[sector];
    }

    assert_eq!(repair_texfat_metadata(&sectors, 0), Err(EIO));
    {
        let disk = &sectors.borrow().0;
        assert_eq!(disk[0], before[0]);
        assert_eq!(disk[24..24 + fat_blocks], before[24..24 + fat_blocks]);
        assert_eq!(disk[heap..heap + 4], before[heap..heap + 4]);
        assert_eq!(disk[heap + 7..heap + 10], before[heap + 7..heap + 10]);
    }
    assert_eq!(repair_texfat_metadata(&sectors, 2), Ok(1));
    assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));
    let disk = sectors.borrow().0.clone();
    assert_eq!(disk[0][106], before[0][106] ^ 1);
    let new_fat = &disk[24 + fat_blocks];
    assert_eq!(le32_for_test(new_fat, 2 * 4), 12);
    assert_eq!(le32_for_test(new_fat, 12 * 4), 13);
    assert_eq!(le32_for_test(new_fat, 13 * 4), u32::MAX);
    assert_eq!(disk[heap + 7..heap + 10], before[heap + 7..heap + 10]);
    let disk = Disk(disk);
    let capacity = disk.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    for (cluster, allocated) in [(9, false), (10, false), (12, true), (13, true)] {
        assert_eq!(fs.cluster_allocated(cluster), Ok(allocated));
    }
    let file = fs.lookup(fs.root(), "é").unwrap();
    let mut data = [0];
    assert_eq!(fs.read(file, 512, &mut data), Ok(1));
    assert_eq!(data, [0x77]);
}

#[test]
fn texfat_name_hash_repair_keeps_the_selector_and_padding_for_in_place_edits() {
    for active in 0..=1 {
        for dirty in [false, true] {
            let (mut disk, heap, _) = texfat_sample(active);
            disk.0[0][106] = active as u8 | (u8::from(dirty) << 1);
            let padding = &mut disk.0[heap][192..224];
            padding[0] = 0xa1;
            seal_primary_set(padding);
            let expected = disk.0.clone();
            disk.0[heap][96 + 36] ^= 1;
            let sectors = Rc::new(RefCell::new(disk));
            assert_eq!(repair_texfat_metadata(&sectors, 3), Ok(1));
            assert_eq!(sectors.borrow().0, expected);
            assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));
        }
    }
}

#[test]
fn texfat_repairs_fat_tails_and_in_place_name_hashes_together() {
    let (mut disk, heap, _) = texfat_sample(0);
    let root = disk.0[heap];
    put32(&mut disk.0[24], 7 * 4, 0);
    disk.0[heap][96 + 36] ^= 1;
    let sectors = Rc::new(RefCell::new(disk));
    assert_eq!(repair_texfat_metadata(&sectors, 0), Err(EIO));
    assert_eq!(sectors.borrow().0[0][106] & 3, 2);
    assert_eq!(sectors.borrow().0[heap], root);
    assert_eq!(repair_texfat_metadata(&sectors, 2), Ok(1));
    assert_eq!(sectors.borrow().0[0][106] & 3, 3);
    assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));
}

#[test]
fn texfat_resumes_in_place_hash_repair_across_blocks() {
    let (mut disk, heap) = writable_texfat_sample();
    let mut records: [u8; 160] = disk.0[heap + 7][..160].try_into().unwrap();
    disk.0[heap][480..].copy_from_slice(&records[..32]);
    disk.0[heap + 7][..128].copy_from_slice(&records[32..]);
    disk.0[heap + 7][128] = 0;
    let original = disk.0.clone();
    records[36] ^= 1;
    seal_primary_set(&mut records);
    disk.0[heap][480..].copy_from_slice(&records[..32]);
    disk.0[heap + 7][..128].copy_from_slice(&records[32..]);
    let sectors = Rc::new(RefCell::new(disk));
    assert_eq!(repair_texfat_metadata(&sectors, 1), Err(EIO));
    {
        let disk = sectors.borrow();
        assert_eq!(disk.0[0][106] & 3, 2);
        assert_eq!(disk.0[heap], original[heap]);
        assert_eq!(disk.0[heap + 7][4], records[36]);
    }
    assert_eq!(repair_texfat_metadata(&sectors, 3), Ok(1));
    let mut expected = original;
    expected[0][106] |= 2;
    assert_eq!(sectors.borrow().0, expected);
    assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));

    // The first entry's hash shares the second cluster with another repair.
    let mut disk = sectors.borrow_mut();
    disk.0[heap + 7][4] ^= 1;
    let mut second: [u8; 96] = records[..96].try_into().unwrap();
    second[1] = 2;
    second[33] = 1;
    second[35] = 1;
    put16(&mut second, 36, sum16(b"X\0".iter().copied()) ^ 1);
    second[40..64].fill(0);
    second[66..96].fill(0);
    second[66] = b'x';
    seal_primary_set(&mut second);
    disk.0[heap + 7][128..224].copy_from_slice(&second);
    disk.0[heap + 7][224] = 0;
    drop(disk);
    assert_eq!(repair_texfat_metadata(&sectors, 3), Ok(2));
    assert_eq!(sectors.borrow().0[0][106] & 3, 3);
    assert_eq!(repair_texfat_metadata(&sectors, 0), Ok(0));
}

#[test]
fn texfat_9p_metadata_follows_the_published_pair_even_when_the_last_flush_fails() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::Timespec;

    fn clock() -> Result<Timespec, u32> {
        Ok(Timespec::new(1_700_000_000, 0))
    }

    for (flushes, legacy) in [
        (0, false),
        (1, false),
        (4, false),
        (0, true),
        (1, true),
        (4, true),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        if legacy {
            let directory = &mut disk.0[heap + 7];
            directory[1] = 2;
            directory[96..160].fill(0);
            seal_primary_set(&mut directory[..96]);
        }
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut workspace = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(clock)
            .with_texfat_workspace(&mut workspace, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let request = SetAttributes {
            uid: Some(123),
            gid: Some(456),
            size: legacy.then_some(300),
            ..Default::default()
        };
        assert_eq!(
            export.setattr(file, request, None),
            if flushes == 4 { Ok(()) } else { Err(EIO) }
        );
        let expected_uid = if flushes == 0 { 0 } else { 123 };
        let expected_size = if legacy && flushes != 0 { 300 } else { 600 };
        assert_eq!(export.stat(file).st_uid, expected_uid);
        assert_eq!(export.stat(file).st_size, expected_size);
        assert_eq!(export.walk(root, "é".as_bytes()), Ok(file));
        if flushes < 2 {
            assert_eq!(
                export.setattr(
                    file,
                    SetAttributes {
                        uid: Some(789),
                        ..Default::default()
                    },
                    None
                ),
                Err(EROFS)
            );
        } else {
            export
                .setattr(
                    file,
                    SetAttributes {
                        mode: Some(0o640),
                        ..Default::default()
                    },
                    None,
                )
                .unwrap();
            assert_eq!(export.stat(file).st_mode & 0o7777, 0o640);
        }
        let disk = Disk(sectors.borrow().0.clone());
        if flushes < 2 {
            assert_eq!(disk.0[heap + 7], original[heap + 7]);
        }
        let capacity = disk.capacity();
        let mut remount_case = Box::new([0; 65536]);
        let mut remount = Filesystem::mount(disk, 0, capacity, &mut remount_case).unwrap();
        let entry = remount.lookup(remount.root(), "é").unwrap();
        assert_eq!(entry.unix.unwrap_or_default().uid, expected_uid);
        assert_eq!(
            entry.unix.and_then(|unix| unix.mode),
            (flushes == 4).then_some(0o640)
        );
        assert_eq!(entry.ctime.is_some(), !legacy || flushes != 0);
        assert_eq!(entry.stream.data_length, expected_size as u64);
    }
}

#[test]
fn texfat_updates_legacy_unix_metadata_when_record_needs_more_space() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::Timespec;

    for (flushes, separators, crosses_sector) in [
        (0, 0, false),
        (1, 0, false),
        (3, 0, false),
        (0, 1, false),
        (1, 1, false),
        (3, 1, false),
        (0, 6, false),
        (1, 6, false),
        (2, 6, false),
        (4, 6, false),
        (5, 6, false),
        (6, 6, false),
        (3, 0, true),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let mut legacy: [u8; 96] = disk.0[heap + 7][..96].try_into().unwrap();
        legacy[1] = 2;
        seal_primary_set(&mut legacy);
        disk.0[heap + 7].fill(0);
        if crosses_sector {
            for offset in (160..480).step_by(96) {
                let padding = &mut disk.0[heap][offset..offset + 32];
                padding[0] = 0xa1;
                seal_primary_set(padding);
            }
            disk.0[heap][480..].copy_from_slice(&legacy[..32]);
            disk.0[heap + 7][..64].copy_from_slice(&legacy[32..]);
        } else {
            disk.0[heap][96..192].copy_from_slice(&legacy);
            for index in 0..separators {
                let start = 192 + index * 32;
                let padding = &mut disk.0[heap][start..start + 32];
                padding[0] = 0xa1;
                seal_primary_set(padding);
            }
            if separators == 1 {
                let live_tail = &mut disk.0[heap + 7][..32];
                live_tail[0] = 0xa1;
                seal_primary_set(live_tail);
            } else {
                disk.0[heap][192 + separators * 32] = 0;
            }
        }
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let request = SetAttributes {
            uid: Some(123),
            gid: Some(456),
            mode: Some(0o640),
            ..Default::default()
        };
        let result = export.setattr(file, request, None);
        let disk = Disk(sectors.borrow().0.clone());
        if crosses_sector {
            assert_eq!(result, Err(crate::ENOTSUP));
            assert_eq!(disk.0, original);
            continue;
        }
        let needs_relocation = separators == 6;
        let published = flushes >= if needs_relocation { 5 } else { 1 };
        let required = if needs_relocation { 6 } else { 3 };
        assert_eq!(result, if flushes == required { Ok(()) } else { Err(EIO) });
        assert_eq!(export.stat(file).st_uid, if published { 123 } else { 0 });
        assert_eq!(export.walk(root, "é".as_bytes()), Ok(file));
        let separator_end = 192 + separators * 32;
        assert_eq!(disk.0[heap][192..separator_end], original[heap][192..separator_end]);
        if !needs_relocation {
            assert_eq!(disk.0[0][106] & 3, if flushes == 3 { 0 } else { 2 });
            assert_eq!(disk.0[1..heap], original[1..heap]);
            assert_eq!(disk.0[heap + 1..], original[heap + 1..]);
        }
        drop(export);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let entry = fs.lookup(fs.root(), "é").unwrap();
        let expected_offset = match (separators, published, flushes) {
            (1, true, _) => 224,
            (6, true, _) => 608,
            (6, false, 2..) => 512,
            _ => 96,
        };
        assert_eq!(entry.offset, expected_offset);
        assert_eq!(entry.unix.map(|unix| unix.uid), published.then_some(123));
        assert_eq!(entry.unix.map(|unix| unix.gid), published.then_some(456));
        assert_eq!(
            entry.unix.and_then(|unix| unix.mode),
            published.then_some(0o640)
        );
        assert_eq!(
            entry.ctime,
            published.then_some(Timespec::new(1_700_000_000, 0))
        );
        assert_eq!(entry.stream.data_length, 600);
    }
}

#[test]
fn texfat_updates_existing_unix_metadata_after_moving_a_split_entry() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::Timespec;

    let now = Timespec::new(1_700_000_000, 0);
    for (start, resize, flushes, offset) in [
        (416, false, 0, 416),
        (416, false, 1, 96),
        (416, false, 5, 512),
        (416, false, 12, 512),
        (416, true, 0, 416),
        (416, true, 1, 96),
        (416, true, 5, 512),
        (416, true, 7, 512),
        (416, true, 8, 512),
        (416, true, 12, 512),
        (480, true, 5, 512),
        (480, true, 12, 512),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let records = disk.0[heap + 7];
        let in_first = 512 - start;
        disk.0[heap][start..].copy_from_slice(&records[..in_first]);
        disk.0[heap + 7].fill(0);
        disk.0[heap + 7][..160 - in_first].copy_from_slice(&records[in_first..160]);
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_clock(|| Ok(Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let before = export.stat(file);
        let request = SetAttributes {
            uid: Some(123),
            gid: Some(456),
            mode: Some(0o6750),
            size: resize.then_some(1),
            ..Default::default()
        };
        let complete = flushes == 12;
        let published = flushes >= 8;
        assert_eq!(
            export.setattr(file, request, None),
            if complete { Ok(()) } else { Err(EIO) },
            "start={start}, resize={resize}, flushes={flushes}"
        );
        assert_eq!(export.walk(root, "é".as_bytes()), Ok(file));
        assert_eq!(export.stat(file).st_ino, before.st_ino);
        drop(export);

        let snapshot = Disk(sectors.borrow().0.clone());
        let mut remount = Filesystem::mount(snapshot, 0, capacity, &mut table).unwrap();
        let file = remount.lookup(remount.root(), "é").unwrap();
        assert_eq!(file.offset, offset);
        assert_eq!(
            file.unix,
            Some(if published {
                UnixMetadata {
                    uid: 123,
                    gid: 456,
                    mode: Some(0o750),
                    ..UnixMetadata::default()
                }
            } else {
                UnixMetadata::default()
            })
        );
        assert_eq!(file.change_time(), if published { now } else { before.st_ctim });
        let shrunk = published && resize;
        assert_eq!(file.stream.data_length, if shrunk { 1 } else { 600 });
        assert_eq!(remount.cluster_allocated(7), Ok(!shrunk));
        let mut data = [0];
        assert_eq!(remount.read(file, 0, &mut data), Ok(1));
        assert_eq!(data, [0x55]);
        assert_eq!(remount.read(file, 512, &mut data), Ok(usize::from(!shrunk)));
        if !shrunk {
            assert_eq!(data, [0x77]);
        }
    }
}

#[test]
fn texfat_renames_a_first_cluster_root_entry() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let old = "é".as_bytes();
    let new = b"longer-than-fifteen-units";
    for (flushes, separators, stale_next) in [
        (0, 0, false), (1, 0, false), (6, 0, false),
        (0, 1, false), (1, 1, false), (6, 1, false),
        (0, 2, false), (1, 2, false), (6, 2, false),
        (0, 2, true), (1, 2, true), (2, 2, true), (3, 2, true), (4, 2, true), (6, 2, true),
        (0, 3, false), (1, 3, false), (6, 3, false),
        (0, 3, true), (1, 3, true), (3, 3, true), (4, 3, true), (6, 3, true),
        (0, 4, false), (1, 4, false), (2, 4, false), (4, 4, false), (5, 4, false), (6, 4, false),
        (3, 8, false),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let entry_sector = disk.0[heap + 7];
        let source_offset = if separators == 3 { 320 } else { 96 };
        disk.0[heap][source_offset..source_offset + 160].copy_from_slice(&entry_sector[..160]);
        disk.0[heap + 7].fill(0);
        if stale_next {
            disk.0[heap + 7][0] = 0xff;
        }
        if separators == 3 {
            disk.0[heap][480] = 0;
        } else {
            for index in 0..separators {
                let start = 256 + 32 * index;
                let padding = &mut disk.0[heap][start..start + 32];
                padding[0] = 0xa1;
                seal_primary_set(padding);
                if start + 32 < 512 {
                    disk.0[heap][start + 32] = 0;
                }
            }
        }
        // This stale record must remain hidden behind the end marker.
        if separators == 1 {
            disk.0[heap][480] = 0xff;
        }
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, old).unwrap();
        let inode = export.stat(file).st_ino;
        assert_eq!(export.rename((root, old), (root, old)), Ok(()));
        assert!(sectors.borrow().0 == original, "renaming a file to itself changed the image");
        assert_eq!(
            export.rename((root, b"absent"), (root, b"absent")),
            Err(crate::ENOENT)
        );
        let result = export.rename((root, old), (root, new));
        if separators == 8 {
            assert_eq!(result, Err(crate::ENOTSUP));
            assert_eq!(sectors.borrow().0, original);
            continue;
        }
        let moved_to_next_cluster = separators == 4;
        assert_eq!(result, if flushes == 6 { Ok(()) } else { Err(EIO) });
        let published = flushes >= if moved_to_next_cluster { 5 } else if stale_next { 4 } else { 1 };
        let (visible, missing) = if published {
            (new.as_slice(), old)
        } else {
            (old, new.as_slice())
        };
        assert_eq!(export.walk(root, visible), Ok(file));
        assert_eq!(export.walk(root, missing), Err(crate::ENOENT));
        assert_eq!(export.stat(file).st_ino, inode);

        let final_name = if flushes == 6 && !stale_next && !moved_to_next_cluster {
            export.rename((root, new), (root, b"short")).unwrap();
            assert_eq!(export.walk(root, b"short"), Ok(file));
            b"short".as_slice()
        } else {
            visible
        };
        let disk = Disk(sectors.borrow().0.clone());
        if separators == 1 {
            assert_eq!(disk.0[heap][256..288], original[heap][256..288]);
            assert_eq!(disk.0[heap][480], if published { 0 } else { 0xff });
        }
        if separators == 2 {
            assert_eq!(disk.0[heap][256..320], original[heap][256..320]);
        }
        if stale_next {
            assert_eq!(disk.0[heap + 7][0], if flushes == 0 { 0xff } else { 0 });
            assert_eq!(disk.0[0][106] & 1, 0);
        } else if !moved_to_next_cluster {
            assert_eq!(disk.0[0][106] & 3, if flushes == 6 { 0 } else { 2 });
            assert_eq!(disk.0[1..heap], original[1..heap]);
            assert_eq!(disk.0[heap + 1..], original[heap + 1..]);
        }
        drop(export);
        let mut remount = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let entry = remount
            .lookup(remount.root(), core::str::from_utf8(final_name).unwrap())
            .unwrap();
        assert_eq!(entry.stream.data_length, 600);
        let expected_offset = match (separators, published, flushes) {
            (1, true, _) => 288,
            (2, true, _) => 320,
            (4, true, _) => 672,
            (4, false, 2..) => 512,
            _ => source_offset as u64,
        };
        assert_eq!(entry.offset, expected_offset);
        assert_eq!(entry.unix, Some(UnixMetadata::default()));
        assert!(entry.ctime.is_some());
    }
}

#[test]
fn texfat_saves_a_case_only_rename() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let (disk, _) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(8),
    };
    let capacity = device.capacity();
    let mut table = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];
    let fs = Filesystem::mount(device, 0, capacity, &mut table)
        .unwrap()
        .with_texfat_workspace(&mut claimed, &mut stack);
    let mut nodes = Box::new(ExfatNodes::new());
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, "é".as_bytes()).unwrap();
    let inode = export.stat(file).st_ino;
    assert_eq!(export.rename((root, "é".as_bytes()), (root, "É".as_bytes())), Ok(()));
    assert_eq!(export.walk(root, "É".as_bytes()), Ok(file));
    assert_eq!(export.stat(file).st_ino, inode);
    drop(export);

    let disk = Disk(sectors.borrow().0.clone());
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
    let root = fs.root();
    let entry = fs.lookup(root, "é").unwrap();
    let mut spelling = [0; 765];
    assert_eq!(fs.entry_name(root, entry, &mut spelling), Ok("É"));
}

#[test]
fn texfat_renames_split_entries_when_the_changed_records_share_a_block() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let old = "AAAAAAAAAAAAAAAA";
    let new = "BAAAAAAAAAAAAAAA";
    let outside = "AAAAAAAAAAAAAAAB";
    let now = crate::stat::Timespec::new(1_700_000_000, 0);
    for (start, clock, flushes, name, expected, published) in [
        (416, false, 8, new, Ok(()), true),
        (416, false, 0, new, Err(EIO), false),
        (416, false, 1, new, Err(EIO), true),
        (416, false, 8, outside, Err(crate::ENOTSUP), false),
        (416, true, 8, new, Err(crate::ENOTSUP), false),
        (320, true, 8, new, Ok(()), true),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let source = disk.0[heap + 7];
        let mut records = [0; 224];
        records[..96].copy_from_slice(&source[..96]);
        records[1] = 6;
        records[35] = old.len() as u8;
        put16(&mut records, 36, sum16(old.bytes().flat_map(|unit| [unit, 0])));
        for index in (66..96).step_by(2) {
            put16(&mut records, index, u16::from(b'A'));
        }
        records[96] = 0xc1;
        put16(&mut records, 98, u16::from(b'A'));
        records[128..192].copy_from_slice(&source[96..160]);
        records[192] = 0xe3; // Benign secondary with no allocation.
        seal_primary_set(&mut records);
        let in_first = 512 - start;
        if expected == Err(crate::ENOTSUP) {
            // Preserve the layouts that cannot be packed into the first block.
            let padding = &mut disk.0[heap][256..288];
            padding[0] = 0xa1;
            seal_primary_set(padding);
        }
        disk.0[heap][start..].copy_from_slice(&records[..in_first]);
        disk.0[heap + 7].fill(0);
        disk.0[heap + 7][..records.len() - in_first].copy_from_slice(&records[in_first..]);
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let fs = if clock {
            fs.with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
        } else {
            fs
        };
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, old.as_bytes()).unwrap();
        let before = export.stat(file);
        assert_eq!(export.rename((root, old.as_bytes()), (root, name.as_bytes())), expected);
        let (visible, missing) = if published { (name, old) } else { (old, name) };
        assert_eq!(export.walk(root, visible.as_bytes()), Ok(file));
        assert_eq!(export.walk(root, missing.as_bytes()), Err(crate::ENOENT));
        assert_eq!(export.stat(file).st_ino, before.st_ino);
        drop(export);

        let snapshot = sectors.borrow().0.clone();
        assert_eq!(snapshot[heap + 7], original[heap + 7]);
        if expected == Err(crate::ENOTSUP) {
            assert_eq!(snapshot, original);
        }
        let mut remount = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
        let entry = remount.lookup(remount.root(), visible).unwrap();
        assert_eq!(remount.lookup(remount.root(), missing), Err(crate::ENOENT));
        assert_eq!(entry.offset, start as u64);
        assert_eq!(entry.stream.data_length, 600);
        assert_eq!(entry.change_time(), if clock && published { now } else { before.st_ctim });
    }
}

#[test]
fn texfat_replaces_a_first_cluster_root_entry() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let old = "é".as_bytes();
    let owner = UnixMetadata { uid: 123, ..UnixMetadata::default() };
    for layout in 0..6 {
        let relocated = matches!(layout, 1 | 2);
        let move_both = layout == 2;
        let split = layout == 3;
        let split_target = layout >= 4;
        let following_target = layout == 5;
        let target = if relocated {
            b"longer-target-name".as_slice()
        } else {
            b"target".as_slice()
        };
        let budgets: &[usize] = if following_target {
            &[5]
        } else if move_both {
            &[0, 1, 2, 3, 4, 5, 10]
        } else {
            &[0, 1, 2, 5]
        };
        for &flushes in budgets {
            let (mut disk, heap) = writable_texfat_sample();
            let source = disk.0[heap + 7];
            disk.0[heap + 7].fill(0);
            let target_offset = if relocated {
                let original = &mut disk.0[heap][96..224];
                original.copy_from_slice(&source[..128]);
                original[1] = 3;
                original[96..].copy_from_slice(&owner.encode());
                seal_primary_set(original);

                let separator = &mut disk.0[heap][224..320];
                separator.copy_from_slice(&source[..96]);
                separator[1] = 2;
                separator[33] = 1;
                separator[35] = 1;
                put16(separator, 36, sum16("K".encode_utf16().flat_map(u16::to_le_bytes)));
                separator[40..64].fill(0);
                separator[66..].fill(0);
                separator[66] = b'k';
                seal_primary_set(separator);
                320
            } else if split {
                let mut records = [0; 192];
                records[..160].copy_from_slice(&source[..160]);
                records[1] = 5;
                records[160] = 0xe3; // Benign secondary with no allocation.
                seal_primary_set(&mut records);
                disk.0[heap][352..].copy_from_slice(&records[..160]);
                disk.0[heap + 7][..32].copy_from_slice(&records[160..]);
                96
            } else {
                disk.0[heap][96..256].copy_from_slice(&source[..160]);
                if split_target { 448 } else { 256 }
            };
            let length = match layout {
                1 => 160,
                2 => 128,
                _ => 96,
            };
            let end = target_offset + length;
            let mut target_records = [0; 160];
            let records = &mut target_records[..length];
            records[..64].copy_from_slice(&source[..64]);
            records[1] = (length / 32 - 1) as u8;
            records[33] = 3;
            records[35] = target.len() as u8;
            put16(
                records,
                36,
                sum16(target.iter().flat_map(|byte| [byte.to_ascii_uppercase(), 0])),
            );
            put64(records, 40, 1);
            put32(records, 52, 8);
            put64(records, 56, 1);
            for (record, chunk) in records[64..].chunks_exact_mut(32).zip(target.chunks(15)) {
                record[0] = 0xc1;
                for (field, &byte) in record[2..].chunks_exact_mut(2).zip(chunk) {
                    field[0] = byte;
                }
            }
            if layout == 1 {
                records[128..].copy_from_slice(&UnixMetadata::default().encode());
            }
            seal_primary_set(records);
            let in_first = length.min(512 - target_offset);
            disk.0[heap][target_offset..target_offset + in_first].copy_from_slice(&records[..in_first]);
            disk.0[heap + 7][..length - in_first].copy_from_slice(&records[in_first..]);
            if following_target {
                let neighbor = &mut disk.0[heap + 7][32..128];
                neighbor.copy_from_slice(records);
                neighbor[33] = 1;
                neighbor[35] = 1;
                put16(neighbor, 36, sum16("K".encode_utf16().flat_map(u16::to_le_bytes)));
                neighbor[40..64].fill(0);
                neighbor[66..].fill(0);
                neighbor[66] = b'k';
                seal_primary_set(neighbor);
            }
            if move_both {
                let padding = &mut disk.0[heap][end..end + 32];
                padding[0] = 0xa1;
                seal_primary_set(padding);
                disk.0[heap][end + 32] = 0;
            } else if !split && !split_target {
                disk.0[heap][end] = 0;
            }
            disk.0[heap + 6][0] = b'R';
            let original = following_target.then(|| disk.0.clone());
            let sectors = Rc::new(RefCell::new(disk));
            let device = WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(flushes),
            };
            let capacity = device.capacity();
            let mut upcase = Box::new([0; 65536]);
            let mut claimed = [0; 1024];
            let mut stack = [RepairCursor::new(); 4];
            let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let now = crate::stat::Timespec::new(1_700_000_000, 0);
            let fs = if split || split_target {
                fs.with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            } else {
                fs
            };
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let source = export.walk(root, old).unwrap();
            let replaced = export.walk(root, target).unwrap();
            if let Some(original) = original {
                let neighbor = export.walk(root, b"k").unwrap();
                assert_eq!(export.rename((root, old), (root, target)), Err(crate::ENOTSUP));
                assert_eq!(export.walk(root, old), Ok(source));
                assert_eq!(export.walk(root, target), Ok(replaced));
                assert_eq!(export.walk(root, b"k"), Ok(neighbor));
                assert_eq!(sectors.borrow().0, original);
                continue;
            }
            export.retain(replaced);
            let inode = export.stat(source).st_ino;
            let published = flushes >= if move_both { 5 } else { 1 };
            let complete = flushes == if move_both { 10 } else { 5 };
            assert_eq!(
                export.rename((root, old), (root, target)),
                if complete { Ok(()) } else { Err(EIO) }
            );
            assert_eq!(export.stat(source).st_ino, inode);
            assert_eq!(
                export.walk(root, target),
                Ok(if published { source } else { replaced })
            );
            assert_eq!(export.stat(replaced).st_nlink, u32::from(!published));
            let mut byte = [0];
            assert_eq!(export.read(replaced, 0, &mut byte), Ok(1));
            assert_eq!(byte, *b"R");
            export.release(replaced);

            let snapshot = sectors.borrow().0.clone();
            if split_target {
                assert_eq!(&snapshot[heap + 7][..32], &target_records[64..96]);
                assert!(snapshot[heap + 7][32..].iter().all(|&byte| byte == 0));
                assert_eq!(snapshot[heap][448], if published { 0 } else { 0x85 });
            }
            if split {
                assert_eq!(snapshot[heap + 7][0], 0xe3);
                assert!(snapshot[heap + 7][1..].iter().all(|&byte| byte == 0));
            }
            if !move_both {
                assert_eq!(snapshot[0][106] & 2, if complete { 0 } else { 2 });
            }
            drop(export);
            let mut remount = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
            assert_eq!(remount.cluster_allocated(8), Ok(!complete));
            assert_eq!(remount.lookup(remount.root(), "é").is_ok(), !published);
            let entry = remount.lookup(remount.root(), core::str::from_utf8(target).unwrap()).unwrap();
            if split_target {
                assert_eq!(entry.offset, if published { 96 } else { target_offset as u64 });
                if published {
                    assert_eq!(entry.change_time(), now);
                }
            }
            if split {
                assert_eq!(entry.offset, if published { 352 } else { target_offset as u64 });
                if published {
                    assert_eq!(entry.change_time(), now);
                }
            }
            if relocated {
                assert_eq!(remount.lookup(remount.root(), "k").unwrap().offset, 224);
                let offset = match (move_both, published, flushes) {
                    (true, true, _) => 768,
                    (true, false, 2..) => 640,
                    _ => target_offset as u64,
                };
                assert_eq!(entry.offset, offset);
                let attributes = if published {
                    Some(owner)
                } else {
                    (!move_both).then_some(UnixMetadata::default())
                };
                assert_eq!(entry.unix, attributes);
            }
            assert_eq!(remount.read(entry, 0, &mut byte), Ok(1));
            assert_eq!(byte, [if published { 0x55 } else { b'R' }]);
        }
    }
}

fn writable_texfat_sample() -> (Disk, usize) {
    let (mut disk, heap, _) = texfat_sample(0);
    let mut set = [0; 160];
    set[..96].copy_from_slice(&disk.0[heap][96..192]);
    set[1] = 4;
    set[96..128].copy_from_slice(&UnixMetadata::default().encode());
    set[128..].copy_from_slice(&super::directory::ChangeTime::encode(
        crate::stat::Timespec::default(),
    ));
    seal_primary_set(&mut set);
    disk.0[heap + 7][..set.len()].copy_from_slice(&set);
    for record in disk.0[heap][96..].chunks_exact_mut(32) {
        record.fill(0);
        record[0] = 1;
    }
    disk.0[0][106] = 0;
    put32(&mut disk.0[24], 2 * 4, 9);
    put32(&mut disk.0[24], 9 * 4, u32::MAX);
    disk.0[heap + 1][0] |= (1 << 5) | (1 << 7);
    (disk, heap)
}

#[test]
fn texfat_writes_copy_only_touched_clusters_and_publish_data_with_the_entry() {
    for flushes in [0, 2] {
        let (disk, heap) = writable_texfat_sample();
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let mut fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let parent = fs.root();
        let mut entry = fs.lookup(parent, "é").unwrap();
        assert_eq!(
            fs.write_file(parent, &mut entry, 515, b"XY"),
            if flushes == 0 { Err(EIO) } else { Ok(2) }
        );
        assert_eq!(entry.stream.first_cluster, 5);
        let expected = if flushes == 0 {
            b"\x77\0\0\0\0"
        } else {
            b"\x77\0\0XY"
        };
        let mut data = [0; 5];
        assert_eq!(fs.read(entry, 512, &mut data), Ok(5));
        assert_eq!(&data, expected);
        let disk = sectors.borrow().0.clone();
        assert_eq!(disk[heap + 3], original[heap + 3]);
        assert_eq!(disk[heap + 5], original[heap + 5]);
        let mut upcase = Box::new([0; 65536]);
        let mut remount = Filesystem::mount(Disk(disk), 0, capacity, &mut upcase).unwrap();
        let entry = remount.lookup(remount.root(), "é").unwrap();
        assert_eq!(remount.read(entry, 512, &mut data), Ok(5));
        assert_eq!(&data, expected);
        assert_eq!(remount.cluster_allocated(7), Ok(flushes == 0));
    }
}

#[test]
fn texfat_create_publishes_directory_growth_and_child_data_together() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let long_root = "R".repeat(255);
    let long_nested = "N".repeat(255);
    for flushes in [0, 10] {
        let (disk, heap) = writable_texfat_sample();
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 8];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let created = export.create(
            root,
            Create {
                name: b"new",
                mode: 0o755,
                gid: 123,
                flags: None,
            },
        );
        if flushes == 0 {
            assert_eq!(created, Err(EIO));
            assert_eq!(export.walk(root, b"new"), Err(crate::ENOENT));
            let disk = &sectors.borrow().0;
            assert_eq!(disk[0], original[0]);
            assert_eq!(disk[heap..heap + 4], original[heap..heap + 4]);
            assert_eq!(disk[heap + 5..heap + 8], original[heap + 5..heap + 8]);
            continue;
        }
        let directory = created.unwrap();
        let request = |name| Create {
            name,
            mode: 0o644,
            gid: 123,
            flags: Some(crate::O_RDWR),
        };
        export.create(root, request(long_root.as_bytes())).unwrap();
        let child = export
            .create(directory, request(long_nested.as_bytes()))
            .unwrap();
        assert!(!export.supports_allocation(child));
        assert_eq!(export.write(child, 0, b"child"), Ok(5));
        export
            .symlink(directory, b"alias", long_nested.as_bytes(), 123)
            .unwrap();

        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(disk.0[heap], original[heap]);
        let mut table = Box::new([0; 65536]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
        assert!(fs.root().data_length > 1024);
        assert_eq!(
            fs.lookup(fs.root(), &long_root).unwrap().stream.data_length,
            0
        );
        let directory = fs.lookup(fs.root(), "new").unwrap();
        assert!(directory.stream.data_length > 1024);
        let child = fs.lookup(directory.stream, &long_nested).unwrap();
        let mut data = [0; 5];
        assert_eq!(fs.read(child, 0, &mut data), Ok(5));
        assert_eq!(&data, b"child");
        let alias = fs.lookup(directory.stream, "alias").unwrap();
        assert!(alias.is_symlink());
        let mut path = [0; 255];
        assert_eq!(fs.read(alias, 0, &mut path), Ok(255));
        assert_eq!(&path, long_nested.as_bytes());
    }
}

#[test]
fn texfat_create_prepares_root_with_an_early_end_marker() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    for (flushes, has_tail) in [
        (0, true),
        (1, true),
        (2, true),
        (3, true),
        (4, true),
        (5, true),
        (10, true),
        (10, false),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let visible = disk.0[heap + 7];
        disk.0[heap][96..256].copy_from_slice(&visible[..160]);
        disk.0[heap][256] = 0;
        let mut hidden: [u8; 160] = visible[..160].try_into().unwrap();
        hidden[35] = 5;
        put16(
            &mut hidden,
            36,
            sum16("GHOST".encode_utf16().flat_map(u16::to_le_bytes)),
        );
        hidden[66..96].fill(0);
        for (field, unit) in hidden[66..].chunks_exact_mut(2).zip("ghost".encode_utf16()) {
            field.copy_from_slice(&unit.to_le_bytes());
        }
        seal_primary_set(&mut hidden);
        disk.0[heap][288..448].copy_from_slice(&hidden);
        disk.0[heap + 7][..160].copy_from_slice(&hidden);
        if !has_tail {
            put32(&mut disk.0[24], 2 * 4, u32::MAX);
            disk.0[heap + 1][0] &= !(1 << 7);
        }

        let original_root = disk.0[heap];
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let request = Create {
            name: b"new",
            mode: 0o644,
            gid: 123,
            flags: Some(crate::O_RDWR),
        };
        let created = export.create(root, request);
        if flushes == 10 {
            let file = created.unwrap();
            assert_eq!(export.write(file, 0, b"new"), Ok(3));
            let link = export.symlink(root, b"alias", b"new", 123).unwrap();
            let mut target = [0; 3];
            assert_eq!(export.read_link(link, &mut target), Ok(3));
            assert_eq!(&target, b"new");
        } else {
            assert_eq!(created, Err(EIO));
        }
        let snapshot = sectors.borrow().0.clone();
        assert_eq!(snapshot[heap][..256], original_root[..256]);
        assert_eq!(snapshot[heap][256], u8::from(flushes >= 2));
        assert_eq!(snapshot[0][106] & 2, if flushes < 3 { 2 } else { 0 });
        drop(export);

        let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
        let original = fs.lookup(fs.root(), "é").unwrap();
        assert_eq!(original.stream.data_length, 600);
        assert_eq!(fs.lookup(fs.root(), "ghost"), Err(crate::ENOENT));
        let created = fs.lookup(fs.root(), "new");
        if flushes >= 5 {
            let new = created.unwrap();
            assert!(new.offset >= u64::from(fs.cluster_size()));
            assert_eq!(new.stream.data_length, if flushes == 10 { 3 } else { 0 });
        } else {
            assert_eq!(created, Err(crate::ENOENT));
        }
    }
}

#[test]
fn texfat_mutations_prepare_nested_directory_with_an_early_end_marker() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, heap) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];
    let mut nodes = Box::new(ExfatNodes::new());
    let request = |name, flags| Create {
        name,
        mode: 0o755,
        gid: 123,
        flags,
    };
    {
        let fs = Filesystem::mount(device(8), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let directory = export.create(root, request(b"legacy", None)).unwrap();
        export
            .create(directory, request(b"old", Some(crate::O_RDWR)))
            .unwrap();
    }
    let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
    let root_stream = fs.root();
    let parent_entry = fs.lookup(root_stream, "legacy").unwrap();
    let directory = parent_entry.stream;
    let parent_size = (parent_entry.next_offset - parent_entry.offset) as usize;
    let mut parent_records = [0; 512];
    assert_eq!(
        fs.volume.read(root_stream, parent_entry.offset, &mut parent_records[..parent_size]),
        Ok(parent_size)
    );
    let cluster = fs.volume.cluster_at(root_stream, (parent_entry.offset / 512) as u32).unwrap();
    let parent_sector = fs.volume.cluster_lba(cluster) as usize;
    assert_ne!(parent_sector, heap);
    assert_eq!(parent_entry.offset / 512, (parent_entry.next_offset - 1) / 512);
    let old = fs.lookup(directory, "old").unwrap();
    let first = fs.volume.cluster_lba(directory.first_cluster) as usize;
    let second_cluster = fs.volume.cluster_at(directory, 1).unwrap();
    let second = fs.volume.cluster_lba(second_cluster) as usize;
    assert_eq!(old.offset, 512);
    let end = (old.next_offset - old.offset) as usize;
    drop(fs);
    let mut legacy = sectors.borrow().0.clone();
    let tail = legacy[second];
    legacy[first][..end].copy_from_slice(&tail[..end]);
    legacy[first][end] = 0;
    legacy[first][end + 32] = 0xff;
    legacy[second][0] = 0xff;
    sectors.borrow_mut().0.clone_from(&legacy);
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let root = fs.root();
        let original = fs.lookup(root, "legacy").unwrap();
        let mut compact = original;
        compact.stream.data_length = 512;
        compact.stream.valid_data_length = 512;
        super::mutation::store_entry_records(&mut fs.volume, root, original, compact).unwrap();
        fs.volume.set_fat(directory.first_cluster, None).unwrap();
        fs.volume.mark_cluster(fs.bitmap, second_cluster, false).unwrap();
    }
    let compact = sectors.borrow().0.clone();
    for (snapshot, grows) in [(&legacy, false), (&compact, true)] {
        sectors.borrow_mut().0.clone_from(snapshot);
        {
            let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let file = export.walk(parent, b"old").unwrap();
            export.link(root, file, b"nested-source").unwrap();
            assert_eq!(export.walk(root, b"nested-source"), Ok(file));
            assert_eq!(export.walk(parent, b"old"), Ok(file));
            assert_eq!(export.stat(file).st_nlink, 2);
            assert_eq!(export.stat(parent).st_size, 1024);
        }
        for flushes in [0, 1, 2, 3, 4, 5, 6] {
            sectors.borrow_mut().0.clone_from(snapshot);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let file = export.walk(parent, b"old").unwrap();
            export.retain(file);
            let inode = export.stat(file).st_ino;
            let renamed = flushes >= 5;
            assert_eq!(
                export.rename((parent, b"old"), (root, b"moved-source")),
                if flushes == 6 { Ok(()) } else { Err(EIO) }
            );
            assert_eq!(export.walk(parent, b"old"), if renamed { Err(crate::ENOENT) } else { Ok(file) });
            assert_eq!(export.walk(root, b"moved-source"), if renamed { Ok(file) } else { Err(crate::ENOENT) });
            assert_eq!(export.stat(file).st_ino, inode);
            assert_eq!(export.stat(file).st_nlink, 1);
            export.release(file);
            drop(export);

            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert_eq!(
                parent.stream.data_length,
                if grows && flushes == 0 { 512 } else { 1024 }
            );
            let old = fs.lookup(parent.stream, "old");
            if renamed {
                assert_eq!(old, Err(crate::ENOENT));
            } else {
                assert_eq!(old.unwrap().offset, if flushes >= 2 { 512 } else { 0 });
            }
            assert_eq!(fs.lookup(fs.root(), "moved-source").is_ok(), renamed);
        }
        for flushes in [0, 1, 2, 3, 4, 5, 8] {
            sectors.borrow_mut().0.clone_from(snapshot);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let name = "é".as_bytes();
            let source = export.walk(root, name).unwrap();
            let target = export.walk(parent, b"old").unwrap();
            export.retain(target);
            let changed = flushes >= 5;
            assert_eq!(
                export.rename((root, name), (parent, b"old")),
                if flushes == 8 { Ok(()) } else { Err(EIO) }
            );
            assert_eq!(export.walk(parent, b"old"), Ok(if changed { source } else { target }));
            assert_eq!(export.walk(root, name), if changed { Err(crate::ENOENT) } else { Ok(source) });
            assert_eq!(export.stat(target).st_nlink, u32::from(!changed));
            let mut data = [0];
            assert_eq!(export.read(target, 0, &mut data), Ok(0));
            export.release(target);
            drop(export);

            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert_eq!(parent.stream.data_length, if grows && flushes == 0 { 512 } else { 1024 });
            assert_eq!(fs.lookup(fs.root(), "é").is_ok(), !changed);
            let entry = fs.lookup(parent.stream, "old").unwrap();
            assert_eq!(entry.stream.data_length, if changed { 600 } else { 0 });
            if changed {
                assert_eq!(fs.read(entry, 512, &mut data), Ok(1));
                assert_eq!(data, [0x77]);
            }
        }
    }
    let name = "long".repeat(63);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Operation {
        Create,
        Link,
        Rename,
    }
    for (flushes, operation) in [
        (1, Operation::Create),
        (2, Operation::Create),
        (8, Operation::Create),
        (6, Operation::Link),
        (10, Operation::Link),
        (4, Operation::Rename),
        (8, Operation::Rename),
    ] {
        sectors.borrow_mut().0.clone_from(&legacy);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut fresh_nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut fresh_nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        assert!(export.walk(parent, b"old").is_ok());
        let created = if operation != Operation::Create {
            let file = export.walk(root, "é".as_bytes()).unwrap();
            let result = if operation == Operation::Link {
                export.link(parent, file, name.as_bytes())
            } else {
                export.rename((root, "é".as_bytes()), (parent, name.as_bytes()))
            };
            assert_eq!(
                export.stat(file).st_nlink,
                1 + u32::from(operation == Operation::Link && flushes >= 8)
            );
            assert_eq!(
                export.walk(root, "é".as_bytes()),
                if operation == Operation::Rename && flushes >= 8 {
                    Err(crate::ENOENT)
                } else {
                    Ok(file)
                }
            );
            assert_eq!(
                export.walk(parent, name.as_bytes()),
                if flushes >= 8 {
                    Ok(file)
                } else {
                    Err(crate::ENOENT)
                }
            );
            result.map(|()| file)
        } else {
            export.create(parent, request(name.as_bytes(), Some(crate::O_RDWR)))
        };
        if flushes >= 8 {
            assert_eq!(export.write(created.unwrap(), 0, b"child"), Ok(5));
        } else {
            assert_eq!(created, Err(EIO));
        }
        drop(export);
        let snapshot = sectors.borrow().0.clone();
        assert_eq!(snapshot[first][..end], legacy[first][..end]);
        assert_eq!(snapshot[first][end], u8::from(flushes >= 2));
        let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
        let updated = fs.lookup(fs.root(), "legacy").unwrap().stream;
        assert_eq!(updated.first_cluster, directory.first_cluster);
        assert!(fs.lookup(updated, "old").is_ok());
        if flushes >= 8 {
            assert!(updated.data_length > directory.data_length);
            let mut child = fs.lookup(updated, &name).unwrap();
            if operation == Operation::Link {
                let Links::Alias(inode) = child.links() else {
                    panic!("expected a hard link");
                };
                let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap().stream;
                let object = std::format!("{inode:016X}");
                child = fs.lookup(store, &object).unwrap();
                assert_eq!(child.links(), Links::Backing(2));
            }
            let mut buffer = [0; 5];
            assert_eq!(fs.read(child, 0, &mut buffer), Ok(5));
            assert_eq!(&buffer, b"child");
        } else {
            assert_eq!(updated, directory);
            assert_eq!(fs.lookup(updated, &name), Err(crate::ENOENT));
            if operation != Operation::Create {
                assert_eq!(fs.lookup(fs.root(), "é").unwrap().links(), Links::None);
            }
        }
    }
    let mut split = legacy.clone();
    let parent_start = parent_entry.offset as usize % 512;
    let following = parent_start + parent_size;
    let root_records = legacy[parent_sector];
    assert_eq!(root_records[following], 0);
    split[heap][480..].copy_from_slice(&parent_records[..32]);
    split[parent_sector].fill(0);
    let suffix = &parent_records[32..parent_size];
    split[parent_sector][..suffix.len()].copy_from_slice(suffix);
    split[parent_sector][suffix.len()..suffix.len() + parent_start]
        .copy_from_slice(&root_records[..parent_start]);
    let now = crate::stat::Timespec::new(1_700_000_000, 0);
    for operation in ["create", "link", "rename", "unlink"] {
        sectors.borrow_mut().0.clone_from(&split);
        let fs = Filesystem::mount(device(24), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        assert_ne!(export.stat(parent).st_mtim, now);
        match operation {
            "create" => {
                export.create(parent, request(b"new", Some(crate::O_RDWR))).unwrap();
            }
            "link" => {
                let file = export.walk(root, "é".as_bytes()).unwrap();
                export.link(parent, file, b"new").unwrap();
                assert_eq!(export.walk(parent, b"new"), Ok(file));
            }
            "rename" => export.rename((parent, b"old"), (parent, b"new")).unwrap(),
            _ => export.unlink(parent, b"old", false).unwrap(),
        }
        assert_eq!(export.stat(parent).st_mtim, now);
        drop(export);

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let root = fs.root();
        let parent = fs.lookup(root, "legacy").unwrap();
        assert_eq!(parent.offset, 480);
        assert_eq!(parent.times()[1], now);
        assert_eq!(parent.stream, directory);
        assert_eq!(fs.lookup(parent.stream, "new").is_ok(), operation != "unlink");
        assert_eq!(fs.lookup(parent.stream, "old").is_ok(), matches!(operation, "create" | "link"));
        let mut records = [0; 512];
        assert_eq!(fs.volume.read(root, 512, &mut records[..suffix.len()]), Ok(suffix.len()));
        assert_eq!(&records[..suffix.len()], suffix);
    }

    // Keep the same child directory, with its record in the stable root cluster.
    legacy[heap][96..96 + parent_size].copy_from_slice(&parent_records[..parent_size]);
    for offset in (parent_entry.offset..parent_entry.next_offset).step_by(32) {
        legacy[parent_sector][offset as usize % 512] &= 0x7f;
    }
    let mut needs_growth = legacy.clone();
    needs_growth[heap][96 + parent_size] = 0;
    needs_growth[first].fill(0);
    for record in needs_growth[first][..448 - end].chunks_exact_mut(32) {
        record[0] = 1;
    }
    needs_growth[first][448 - end..448].copy_from_slice(&legacy[first][..end]);
    needs_growth[second].fill(0);
    let long = "x".repeat(255);
    for flushes in 0..=24 {
        sectors.borrow_mut().0.clone_from(&needs_growth);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let old = export.walk(parent, b"old").unwrap();
        let result = export.create(parent, request(long.as_bytes(), Some(crate::O_RDWR)));
        if result.is_ok() {
            assert_eq!(export.walk(root, b"legacy"), Ok(parent));
            assert_eq!(export.walk(parent, b"old"), Ok(old));
        } else {
            assert_eq!(result, Err(EIO), "flush budget {flushes}");
        }
        drop(export);
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "legacy").unwrap();
        assert_eq!(fs.lookup(parent.stream, "old").unwrap().offset, (448 - end) as u64);
        if result.is_ok() || flushes == 24 {
            assert!(result.is_ok());
            assert!(parent.stream.data_length > directory.data_length);
            assert!(fs.lookup(parent.stream, &long).is_ok());
        }
    }
    let now = crate::stat::Timespec::new(1_700_000_000, 0);
    for flushes in [0, 2, 4, 5, 6, 8] {
        sectors.borrow_mut().0.clone_from(&legacy);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut fresh_nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut fresh_nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let old_mtime = export.stat(parent).st_mtim;
        assert_ne!(old_mtime, now);
        let created = export.symlink(parent, b"new", b"old", 123);
        if flushes == 8 {
            assert!(created.is_ok());
        } else {
            assert_eq!(created, Err(EIO));
        }
        let mtime = if flushes >= 5 { now } else { old_mtime };
        assert_eq!(export.stat(parent).st_mtim, mtime, "flush budget {flushes}");
        assert_eq!(export.walk(parent, b"new").is_ok(), flushes >= 6);
        drop(export);

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "legacy").unwrap();
        assert_eq!(parent.stream, directory);
        assert_eq!(parent.times()[1], mtime);
        assert!(fs.lookup(parent.stream, "old").is_ok());
        let child = fs.lookup(parent.stream, "new");
        if flushes >= 6 {
            let child = child.unwrap();
            assert!(child.is_symlink());
            let mut target = [0; 3];
            assert_eq!(fs.read(child, 0, &mut target), Ok(3));
            assert_eq!(&target, b"old");
        } else {
            assert_eq!(child, Err(crate::ENOENT));
        }
    }
    sectors.borrow_mut().0.clone_from(&legacy);
    {
        let fs = Filesystem::mount(device(20), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        export.link(parent, file, b"new").unwrap();
        assert_eq!(export.walk(parent, b"new"), Ok(file));
        assert_eq!(export.stat(file).st_nlink, 2);
        assert_eq!(export.stat(parent).st_mtim, now);
    }
    sectors.borrow_mut().0.clone_from(&legacy);
    {
        let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        export.link(root, file, b"existing-link").unwrap();
    }
    let linked = sectors.borrow().0.clone();
    for flushes in [4, 5, 6, 7, 9] {
        sectors.borrow_mut().0.clone_from(&linked);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let old_mtime = export.stat(parent).st_mtim;
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let result = export.link(parent, file, b"new");
        assert_eq!(result, if flushes == 9 { Ok(()) } else { Err(EIO) });
        let visible = if flushes >= 5 { Ok(file) } else { Err(crate::ENOENT) };
        let links = 2 + u32::from(flushes >= 5);
        let mtime = if flushes >= 7 { now } else { old_mtime };
        assert_eq!(export.walk(parent, b"new"), visible);
        assert_eq!(export.stat(file).st_nlink, links);
        assert_eq!(export.stat(parent).st_mtim, mtime, "flush budget {flushes}");
        drop(export);

        let fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let visible = if flushes >= 5 { Ok(file) } else { Err(crate::ENOENT) };
        assert_eq!(export.walk(parent, b"new"), visible);
        assert_eq!(export.stat(file).st_nlink, links);
        assert_eq!(export.stat(parent).st_mtim, mtime);
    }
    let removable = sectors.borrow().0.clone();
    let later = crate::stat::Timespec::new(1_700_000_002, 0);
    for name in [b"old", b"new"] {
        let alias = name == b"new";
        for flushes in [0, 1, 2, 3, 6] {
            sectors.borrow_mut().0.clone_from(&removable);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_002, 0)))
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let old_mtime = export.stat(parent).st_mtim;
            let file = export.walk(root, "é".as_bytes()).unwrap();
            export.retain(file);
            let result = export.unlink(parent, name, false);
            assert_eq!(result, if flushes == 6 { Ok(()) } else { Err(EIO) });
            let expected_links = 3 - u32::from(alias && flushes != 0);
            let mtime = if flushes >= if alias { 3 } else { 4 } {
                later
            } else {
                old_mtime
            };
            assert_eq!(export.walk(parent, name).is_ok(), flushes == 0);
            assert_eq!(export.stat(parent).st_mtim, mtime, "flush budget {flushes}");
            assert_eq!(export.stat(file).st_nlink, expected_links);
            let mut data = [0];
            assert_eq!(export.read(file, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
            export.release(file);
            drop(export);

            let fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let file = export.walk(root, "é".as_bytes()).unwrap();
            assert_eq!(export.walk(parent, name).is_ok(), flushes == 0);
            assert_eq!(export.stat(parent).st_mtim, mtime);
            assert_eq!(export.stat(file).st_nlink, expected_links);
        }
    }
    for (name, from_root, to_root) in [
        (b"old".as_slice(), false, false),
        (b"new", false, false),
        (b"existing-link", true, false),
        (b"new", false, true),
    ] {
        let stable_name = name == b"old";
        for flushes in [0, 1, 2, 3, 4, 6] {
            sectors.borrow_mut().0.clone_from(&removable);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_002, 0)))
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let source = if from_root { root } else { parent };
            let destination = if to_root { root } else { parent };
            let file = export.walk(source, name).unwrap();
            let old_mtime = export.stat(parent).st_mtim;
            let moved = export.rename((source, name), (destination, b"moved"));
            assert_eq!(moved, if flushes == 6 { Ok(()) } else { Err(EIO) });
            let mtime = if flushes >= if stable_name { 4 } else { 3 } {
                later
            } else {
                old_mtime
            };
            assert_eq!(export.stat(parent).st_mtim, mtime);
            assert_eq!(export.walk(source, name).is_ok(), flushes == 0);
            assert_eq!(
                export.walk(destination, b"moved"),
                if flushes == 0 { Err(crate::ENOENT) } else { Ok(file) }
            );
            if !stable_name {
                assert_eq!(export.stat(file).st_nlink, 3);
            }
            drop(export);

            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert_eq!(parent.stream, directory);
            assert_eq!(parent.times()[1], mtime);
            let name = core::str::from_utf8(name).unwrap();
            let source = if from_root { fs.root() } else { parent.stream };
            let destination = if to_root { fs.root() } else { parent.stream };
            assert_eq!(fs.lookup(source, name).is_ok(), flushes == 0);
            assert_eq!(fs.lookup(destination, "moved").is_ok(), flushes != 0);
        }
    }
    // Fill the second cluster while retaining the deleted records in the first.
    sectors.borrow_mut().0.clone_from(&legacy);
    let fill = "full".repeat(46);
    {
        let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        export.create(parent, request(fill.as_bytes(), Some(crate::O_RDWR))).unwrap();
    }
    let filled = sectors.borrow().0.clone();
    for flushes in [1, 2, 8] {
        sectors.borrow_mut().0.clone_from(&filled);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let created = export.symlink(parent, b"more", b"old", 123);
        assert_eq!(created.is_ok(), flushes == 8);
        if flushes != 8 {
            assert_eq!(created, Err(EIO));
        }
        drop(export);

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "legacy").unwrap();
        assert_eq!(parent.stream, directory);
        assert_eq!(fs.lookup(parent.stream, &fill).unwrap().offset, 512);
        assert_eq!(fs.lookup(parent.stream, "old").unwrap().offset, 0);
        let child = fs.lookup(parent.stream, "more");
        if flushes >= 2 {
            let child = child.unwrap();
            assert!(child.offset < 512);
            let mut target = [0; 3];
            assert_eq!(fs.read(child, 0, &mut target), Ok(3));
            assert_eq!(&target, b"old");
        } else {
            assert_eq!(child, Err(crate::ENOENT));
        }
    }

    // Model an imported directory whose entire chain is the first cluster.
    sectors.borrow_mut().0.clone_from(&legacy);
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let root = fs.root();
        let original = fs.lookup(root, "legacy").unwrap();
        let mut single = original;
        single.stream.data_length = 512;
        single.stream.valid_data_length = 512;
        super::mutation::store_entry_records(&mut fs.volume, root, original, single).unwrap();
        fs.volume.set_fat(directory.first_cluster, None).unwrap();
        fs.volume.mark_cluster(fs.bitmap, second_cluster, false).unwrap();
    }
    let single = sectors.borrow().0.clone();
    let count_orphans = |upcase: &mut UpcaseTable, claimed: &mut [u8], stack: &mut [RepairCursor]| {
        let volume = Volume::mount(device(0), 0, capacity).unwrap();
        let mut orphans = 0;
        find_orphan_extents(volume, upcase, claimed, stack, |extent| {
            orphans += extent.cluster_count;
            Ok(())
        })
        .unwrap();
        orphans
    };
    let baseline_orphans = count_orphans(&mut upcase, &mut claimed, &mut stack);
    for kind in ["file", "directory", "symlink"] {
        let allocated = kind != "file";
        for flushes in [0, 1, 2, 4, 5, 8] {
            sectors.borrow_mut().0.clone_from(&single);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let old_mtime = export.stat(parent).st_mtim;
            let result = match kind {
                "directory" => export.create(parent, request(b"child", None)),
                "symlink" => export.symlink(parent, b"child", b"old", 123),
                _ => export.create(parent, request(b"child", Some(crate::O_RDWR))),
            };
            assert_eq!(result.is_ok(), flushes == 8, "{kind}, flush budget {flushes}");
            if flushes != 8 {
                assert_eq!(result, Err(EIO));
            }
            let visible = flushes >= if allocated { 2 } else { 1 };
            let mtime = if flushes >= if allocated { 5 } else { 4 } {
                now
            } else {
                old_mtime
            };
            assert_eq!(export.walk(parent, b"child").is_ok(), visible);
            assert_eq!(export.stat(parent).st_mtim, mtime);
            drop(export);

            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert_eq!(parent.stream.data_length, 512);
            assert_eq!(parent.times()[1], mtime);
            assert!(fs.lookup(parent.stream, "old").is_ok());
            let child = fs.lookup(parent.stream, "child");
            if visible {
                let child = child.unwrap();
                assert_eq!(child.is_directory(), kind == "directory");
                assert_eq!(child.is_symlink(), kind == "symlink");
                fs.validate_allocation(child.stream).unwrap();
                if child.is_symlink() {
                    let mut target = [0; 3];
                    assert_eq!(fs.read(child, 0, &mut target), Ok(3));
                    assert_eq!(&target, b"old");
                }
            } else {
                assert_eq!(child, Err(crate::ENOENT));
            }
            drop(fs);

            assert_eq!(
                count_orphans(&mut upcase, &mut claimed, &mut stack),
                baseline_orphans + if allocated && flushes == 1 {
                    if kind == "directory" { 2 } else { 1 }
                } else {
                    0
                },
                "{kind}, flush budget {flushes}"
            );
        }
    }
    for (snapshot, first_link, parent_size) in [
        (&single, true, 512),
        (&single, false, 512),
        (&filled, true, 1024),
        (&filled, false, 1024),
    ] {
        sectors.borrow_mut().0.clone_from(snapshot);
        {
            let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let file = if first_link {
                export.create(root, request(b"priming", Some(crate::O_RDWR))).unwrap()
            } else {
                export.walk(root, "é".as_bytes()).unwrap()
            };
            export.link(root, file, b"root-link").unwrap();
        }
        let with_store = sectors.borrow().0.clone();
        for flushes in [0, 1, 2, 3, 4, 8] {
            sectors.borrow_mut().0.clone_from(&with_store);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let source = "é".as_bytes();
            let file = export.walk(root, source).unwrap();
            let inode = export.stat(file).st_ino;
            let old_count = export.stat(file).st_nlink;
            let result = export.link(parent, file, b"new-link");
            assert_eq!(result, if flushes == 8 { Ok(()) } else { Err(EIO) });
            let visible = flushes >= 2;
            assert_eq!(export.walk(root, source), Ok(file));
            assert_eq!(export.walk(parent, b"new-link").is_ok(), visible);
            assert_eq!(export.stat(file).st_ino, inode);
            assert_eq!(export.stat(file).st_nlink, old_count + u32::from(visible));
            drop(export);

            if flushes == 1 {
                let volume = Volume::mount(device(8), 0, capacity).unwrap();
                assert_ne!(volume.geometry().flags & 2, 0);
                assert_eq!(
                    repair_links(
                        volume, &mut upcase, &mut claimed, &mut stack,
                        &mut [RepairLink::default(); 12],
                    ),
                    Ok(1)
                );
            }
            let fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let file = export.walk(root, source).unwrap();
            assert_eq!(export.walk(parent, b"new-link"), if visible { Ok(file) } else { Err(crate::ENOENT) });
            assert_eq!(export.stat(parent).st_size, parent_size);
            if parent_size == 1024 {
                assert!(export.walk(parent, fill.as_bytes()).is_ok());
            }
            assert_eq!(export.stat(file).st_nlink, old_count + u32::from(visible));
            let mut data = [0];
            assert_eq!(export.read(file, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
        }
    }
}

#[test]
fn texfat_converts_a_contiguous_directory_before_mutating_children() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, SetAttributes, Tree};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Operation {
        Create,
        Write,
        Resize,
        Unlink,
    }

    let (mut disk, heap) = writable_texfat_sample();
    // This scenario starts without the unrelated orphan in the repair fixture.
    disk.0[heap + 1][0] &= !(1 << 6);
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];
    let request = |name, flags| Create {
        name,
        mode: 0o755,
        gid: 0,
        flags,
    };
    {
        let fs = Filesystem::mount(device(8), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let directory = export.create(root, request(b"legacy", None)).unwrap();
        export
            .create(directory, request(b"old", Some(crate::O_RDWR)))
            .unwrap();
    }
    let (first_cluster, old_sector, parent_sector, parent_offset, parent_size) = {
        let mut fs = Filesystem::mount(device(8), 0, capacity, &mut upcase).unwrap();
        let root = fs.root();
        let original = fs.lookup(root, "legacy").unwrap();
        let first = original.stream.first_cluster;
        let tail = fs.volume.cluster_at(original.stream, 1).unwrap();
        if tail != first + 1 {
            assert_eq!(fs.cluster_allocated(first + 1), Ok(false));
            fs.volume.copy_cluster(tail, first + 1).unwrap();
            fs.volume.mark_cluster(fs.bitmap, first + 1, true).unwrap();
            fs.volume.mark_cluster(fs.bitmap, tail, false).unwrap();
        }
        let old_sector = fs.volume.cluster_lba(first + 1) as usize;
        let mut updated = original;
        updated.stream.contiguous = true;
        super::mutation::store_entry_records(&mut fs.volume, root, original, updated).unwrap();
        fs.volume.set_fat(first, None).unwrap();
        let size = u64::from(fs.cluster_size());
        let cluster = fs.volume.cluster_at(root, (original.offset / size) as u32).unwrap();
        let parent_sector = fs.volume.cluster_lba(cluster) as u64 + original.offset % size / 512;
        (
            first,
            old_sector,
            parent_sector as usize,
            original.offset as usize % 512,
            (original.next_offset - original.offset) as usize,
        )
    };
    let mut before = sectors.borrow().0.clone();
    let records = before[parent_sector];
    assert_eq!(records[parent_offset + parent_size], 0);
    let directory = &records[parent_offset..parent_offset + parent_size];
    for start in [480, 448] {
        let in_first = 512 - start;
        let suffix = &directory[in_first..];
        before[heap][start..].copy_from_slice(&directory[..in_first]);
        before[parent_sector].fill(0);
        before[parent_sector][..suffix.len()].copy_from_slice(suffix);
        before[parent_sector][suffix.len()..suffix.len() + parent_offset]
            .copy_from_slice(&records[..parent_offset]);
        if start == 480 {
            sectors.borrow_mut().0.clone_from(&before);
            let mut fs = Filesystem::mount(device(24), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let root = fs.root();
            let mut directory = fs.lookup(root, "legacy").unwrap();
            assert_eq!(directory.offset, 480);
            assert_eq!(
                fs.prepare_texfat_directory_chain(&mut directory, Some(root)),
                Err(crate::ENOTSUP)
            );
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let old = export.walk(parent, b"old").unwrap();
            export.open(old, crate::O_RDWR).unwrap();
            assert!(sectors.borrow().0 == before, "opening the file changed the image");
            assert_eq!(export.write(old, 0, b"data"), Ok(4));
            let attributes = SetAttributes {
                uid: Some(123),
                gid: Some(456),
                mode: Some(0o640),
                ..SetAttributes::default()
            };
            assert_eq!(export.setattr(old, attributes, None), Ok(()));
            assert_eq!(
                export.setattr(old, SetAttributes {
                    size: Some(2),
                    ..SetAttributes::default()
                }, None),
                Ok(())
            );
            assert_eq!(export.walk(parent, b"old"), Ok(old));
            let inode = export.stat(old).st_ino;
            let snapshot = sectors.borrow().0.clone();
            assert_eq!(
                export.rename((parent, b"old"), (root, b"moved")),
                Err(crate::ENOTSUP)
            );
            assert!(sectors.borrow().0 == snapshot, "a rejected move changed the image");
            assert_eq!(export.rename((parent, b"old"), (parent, b"new")), Ok(()));
            assert_eq!(export.walk(parent, b"new"), Ok(old));
            assert_eq!(export.walk(parent, b"old"), Err(crate::ENOENT));
            assert_eq!(export.stat(old).st_ino, inode);
            drop(export);

            let snapshot = sectors.borrow().0.clone();
            assert_eq!(snapshot[heap], before[heap]);
            assert_eq!(snapshot[parent_sector], before[parent_sector]);
            let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert!(parent.stream.contiguous);
            assert_eq!(fs.lookup(parent.stream, "old"), Err(crate::ENOENT));
            let old = fs.lookup(parent.stream, "new").unwrap();
            assert_eq!(old.offset, 512);
            assert_eq!(old.stream.data_length, 2);
            let mut data = [0; 4];
            assert_eq!(fs.read(old, 0, &mut data), Ok(2));
            assert_eq!(&data[..2], b"da");
            assert_eq!(
                old.unix,
                Some(UnixMetadata {
                    uid: 123,
                    gid: 456,
                    mode: Some(0o640),
                    ..UnixMetadata::default()
                })
            );
            let cluster = old.stream.first_cluster;
            drop(fs);

            let now = crate::stat::Timespec::new(1_700_000_000, 0);
            let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
                .unwrap()
                .with_clock(|| Ok(crate::stat::Timespec::new(1_700_000_000, 0)))
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let old = export.walk(parent, b"new").unwrap();
            export.retain(old);
            assert_eq!(export.unlink(parent, b"new", false), Ok(()));
            assert_eq!(export.walk(parent, b"new"), Err(crate::ENOENT));
            assert_eq!(export.stat(old).st_nlink, 0);
            assert_eq!(export.read(old, 0, &mut data), Ok(2));
            assert_eq!(&data[..2], b"da");
            export.release(old);
            drop(export);

            let snapshot = sectors.borrow().0.clone();
            assert_eq!(snapshot[parent_sector], before[parent_sector]);
            let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert!(parent.stream.contiguous);
            assert_eq!(parent.times()[1], now);
            assert_eq!(fs.lookup(parent.stream, "new"), Err(crate::ENOENT));
            assert_eq!(fs.cluster_allocated(cluster), Ok(false));

            let first = fs.volume.cluster_lba(parent.stream.first_cluster) as usize;
            let original_stream = parent.stream;
            drop(fs);
            for record in sectors.borrow_mut().0[first].chunks_exact_mut(32) {
                record.fill(0);
                record[0] = 0xa1;
                seal_primary_set(record);
            }
            let original_first = sectors.borrow().0[first];
            let baseline = sectors.borrow().0.clone();
            for flushes in [0, 1, 4, 7, 12] {
                {
                    let mut disk = sectors.borrow_mut();
                    disk.0.clone_from(&baseline);
                    disk.0[first][480] = 0;
                    disk.0[old_sector].fill(0xff);
                }
                let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                    .unwrap()
                    .with_texfat_workspace(&mut claimed, &mut stack);
                let mut nodes = Box::new(ExfatNodes::new());
                let mut export = ExfatExport::new(fs, &mut nodes);
                let root = export.attach(b"root", 0, b"").unwrap();
                let parent = export.walk(root, b"legacy").unwrap();
                let result = export.create(parent, request(b"after-marker", Some(crate::O_RDWR)));
                assert_eq!(result.map(|_| ()), if flushes == 12 { Ok(()) } else { Err(EIO) });
                drop(export);

                let snapshot = sectors.borrow().0.clone();
                assert_eq!(snapshot[first][..480], original_first[..480]);
                assert_eq!(snapshot[first][480], u8::from(flushes >= 4));
                assert_eq!(
                    snapshot[old_sector][0],
                    if flushes >= 7 { 0x85 } else if flushes == 0 { 0xff } else { 0 }
                );
                let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
                let parent = fs.lookup(fs.root(), "legacy").unwrap();
                assert_eq!(parent.stream, original_stream);
                let entry = fs.lookup(parent.stream, "after-marker").map(|entry| entry.offset);
                assert_eq!(entry, if flushes >= 7 { Ok(512) } else { Err(crate::ENOENT) });
            }
            const LONG_NAME: &[u8] = &[b'x'; 255];
            for contiguous in [true, false] {
                sectors.borrow_mut().0.clone_from(&baseline);
                if !contiguous {
                    let mut fs = Filesystem::mount(device(8), 0, capacity, &mut upcase).unwrap();
                    let root = fs.root();
                    let parent = fs.lookup(root, "legacy").unwrap();
                    let mut chained = parent;
                    chained.stream.contiguous = false;
                    super::mutation::store_entry_records(&mut fs.volume, root, parent, chained)
                        .unwrap();
                    fs.volume.set_fat(first_cluster, Some(first_cluster + 1)).unwrap();
                    fs.volume.set_fat(first_cluster + 1, None).unwrap();
                }
                let layout = sectors.borrow().0.clone();
                let expected_stream = Stream { contiguous, ..original_stream };
                for flushes in [0, 1, 2, 8] {
                    {
                        let mut disk = sectors.borrow_mut();
                        disk.0.clone_from(&layout);
                        disk.0[first][384] = 0;
                        disk.0[old_sector].fill(0xff);
                    }
                    let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                        .unwrap()
                        .with_texfat_workspace(&mut claimed, &mut stack);
                    let mut nodes = Box::new(ExfatNodes::new());
                    let mut export = ExfatExport::new(fs, &mut nodes);
                    let root = export.attach(b"root", 0, b"").unwrap();
                    let parent = export.walk(root, b"legacy").unwrap();
                    let result = export.create(parent, request(LONG_NAME, Some(crate::O_RDWR)));
                    assert_eq!(result.map(|_| ()), if flushes == 8 { Ok(()) } else { Err(EIO) });
                    drop(export);

                    let snapshot = sectors.borrow().0.clone();
                    assert_eq!(snapshot[first][..384], original_first[..384]);
                    assert_eq!(snapshot[first][384], if flushes >= 2 { 0x85 } else { 0 });
                    assert_eq!(snapshot[old_sector][0], if flushes == 0 { 0xff } else { 0xc1 });
                    let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
                    let parent = fs.lookup(fs.root(), "legacy").unwrap();
                    assert_eq!(parent.stream, expected_stream);
                    let entry = fs.lookup(parent.stream, core::str::from_utf8(LONG_NAME).unwrap());
                    assert_eq!(
                        entry.map(|entry| (entry.offset, entry.next_offset)),
                        if flushes >= 2 { Ok((384, 1024)) } else { Err(crate::ENOENT) }
                    );
                }
                for fail_primary in [true, false] {
                    {
                        let mut disk = sectors.borrow_mut();
                        disk.0.clone_from(&layout);
                        disk.0[first][384] = 0;
                        disk.0[old_sector].fill(0xff);
                    }
                    let disk = WriteFailure {
                        disk: device(24),
                        sector: fail_primary.then_some(first as u64),
                    };
                    let fs = Filesystem::mount(disk, 0, capacity, &mut upcase)
                        .unwrap()
                        .with_texfat_workspace(&mut claimed, &mut stack);
                    let mut nodes = Box::new(ExfatNodes::new());
                    let mut export = ExfatExport::new(fs, &mut nodes);
                    let root = export.attach(b"root", 0, b"").unwrap();
                    let parent = export.walk(root, b"legacy").unwrap();
                    let source = export.walk(root, "é".as_bytes()).unwrap();
                    let inode = export.stat(source).st_ino;
                    assert_eq!(
                        export.link(parent, source, LONG_NAME),
                        if fail_primary { Err(EIO) } else { Ok(()) }
                    );
                    assert_eq!(export.walk(root, "é".as_bytes()), Ok(source));
                    assert_eq!(export.stat(source).st_nlink, if fail_primary { 1 } else { 2 });
                    assert_eq!(
                        export.walk(parent, LONG_NAME),
                        if fail_primary { Err(crate::ENOENT) } else { Ok(source) }
                    );
                    drop(export);

                    let snapshot = sectors.borrow().0.clone();
                    assert_eq!(snapshot[first][..384], original_first[..384]);
                    assert_eq!(snapshot[first][384], if fail_primary { 0 } else { 0x85 });
                    assert_eq!(snapshot[old_sector][0], 0xc1);
                    assert_eq!(snapshot[0][106] & 2, if fail_primary { 2 } else { 0 });
                    let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
                    let root = fs.root();
                    let parent = fs.lookup(root, "legacy").unwrap();
                    assert_eq!(parent.stream, expected_stream);
                    let name = core::str::from_utf8(LONG_NAME).unwrap();
                    let entry = fs.lookup(parent.stream, name);
                    assert_eq!(
                        entry.map(|entry| (entry.offset, entry.next_offset, entry.links())),
                        if fail_primary {
                            Err(crate::ENOENT)
                        } else {
                            Ok((384, 1024, Links::Alias(inode)))
                        }
                    );
                    assert_eq!(fs.lookup(root, "é").unwrap().links(), Links::Alias(inode));
                    let store = fs.lookup(root, LINK_STORE_NAME).unwrap();
                    let body = fs.lookup(store.stream, &std::format!("{inode:016X}")).unwrap();
                    assert_eq!(body.links(), Links::Backing(2));
                    let mut byte = [0];
                    assert_eq!(fs.read(body, 512, &mut byte), Ok(1));
                    assert_eq!(byte, [0x77]);
                    if fail_primary {
                        drop(fs);
                        let volume = Volume::mount(device(12), 0, capacity).unwrap();
                        assert_eq!(
                            repair_links(
                                volume, &mut upcase, &mut claimed, &mut stack,
                                &mut [RepairLink::default(); 8],
                            ),
                            Ok(1)
                        );
                    }
                }
            }
            sectors.borrow_mut().0 = baseline;
            let fs = Filesystem::mount(device(24), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let file = export
                .create(parent, request(b"created", Some(crate::O_RDWR)))
                .unwrap();
            let link = export.symlink(parent, b"alias", b"created", 123).unwrap();
            export.create(parent, request(b"subdir", None)).unwrap();
            assert_eq!(export.walk(parent, b"created"), Ok(file));
            assert_eq!(export.stat(link).st_gid, 123);
            let full = sectors.borrow().0.clone();
            assert_eq!(
                export.create(parent, request(&[b'a'; 255], Some(crate::O_RDWR))),
                Err(crate::ENOTSUP)
            );
            assert!(sectors.borrow().0 == full, "a create requiring growth changed the image");
            let source = export.walk(root, "é".as_bytes()).unwrap();
            assert_eq!(
                export.link(parent, source, b"sixteen-or-more-letters"),
                Err(crate::ENOTSUP)
            );
            assert!(sectors.borrow().0 == full, "the rejected first link changed the image");
            drop(export);

            let failing_disk = WriteFailure {
                disk: device(24),
                sector: Some(old_sector as u64),
            };
            let fs = Filesystem::mount(failing_disk, 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let source = export.walk(root, "é".as_bytes()).unwrap();
            let inode = export.stat(source).st_ino;
            assert_eq!(export.link(parent, source, b"hard"), Err(EIO));
            assert_eq!(export.walk(parent, b"hard"), Err(crate::ENOENT));
            assert_eq!(export.walk(root, "é".as_bytes()), Ok(source));
            assert_eq!(export.stat(source).st_nlink, 1);
            let mut data = [0];
            assert_eq!(export.read(source, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
            drop(export);
            assert_eq!(sectors.borrow().0[old_sector], full[old_sector]);
            assert_ne!(sectors.borrow().0[0][106] & 2, 0);

            let object = std::format!("{inode:016X}");
            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let root = fs.root();
            let parent = fs.lookup(root, "legacy").unwrap();
            assert_eq!(parent.stream, original_stream);
            assert_eq!(fs.lookup(parent.stream, "hard"), Err(crate::ENOENT));
            assert_eq!(fs.lookup(root, "é").unwrap().links(), Links::Alias(inode));
            let store = fs.lookup(root, LINK_STORE_NAME).unwrap();
            assert_eq!(fs.lookup(store.stream, &object).unwrap().links(), Links::Backing(2));
            drop(fs);

            let volume = Volume::mount(device(12), 0, capacity).unwrap();
            assert_eq!(
                repair_links(
                    volume, &mut upcase, &mut claimed, &mut stack, &mut [RepairLink::default(); 8],
                ),
                Ok(1)
            );
            let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap();
            let body = fs.lookup(store.stream, &object).unwrap();
            assert_eq!(body.links(), Links::Backing(1));
            assert_eq!(fs.read(body, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
            drop(fs);

            let volume = Volume::mount(device(8), 0, capacity).unwrap();
            assert_eq!(
                repair_clean(
                    volume, &mut upcase, &mut claimed, &mut stack, &mut [RepairLink::default(); 8],
                ),
                Ok(true)
            );
            let fs = Filesystem::mount(device(24), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let parent = export.walk(root, b"legacy").unwrap();
            let source = export.walk(root, "é".as_bytes()).unwrap();
            assert_eq!(export.stat(source).st_ino, inode);
            assert_eq!(export.link(parent, source, b"hard"), Ok(()));
            assert_eq!(export.walk(parent, b"hard"), Ok(source));
            assert_eq!(export.stat(source).st_nlink, 2);
            let full = sectors.borrow().0.clone();
            assert_eq!(export.link(parent, source, b"overflow"), Err(crate::ENOTSUP));
            assert!(sectors.borrow().0 == full, "a link requiring growth changed the image");
            drop(export);

            let snapshot = sectors.borrow().0.clone();
            assert_eq!(snapshot[first], original_first);
            let mut fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
            let parent = fs.lookup(fs.root(), "legacy").unwrap();
            assert_eq!(parent.stream, original_stream);
            assert_eq!(fs.lookup(parent.stream, "created").unwrap().offset, 512);
            assert!(fs.lookup(parent.stream, "subdir").unwrap().is_directory());
            let alias = fs.lookup(parent.stream, "alias").unwrap();
            assert!(alias.is_symlink());
            let mut target = [0; 7];
            assert_eq!(fs.read(alias, 0, &mut target), Ok(7));
            assert_eq!(&target, b"created");
            let root = fs.root();
            let hard = fs.lookup(parent.stream, "hard").unwrap();
            assert_eq!(hard.offset, 896);
            assert_eq!(hard.links(), Links::Alias(inode));
            assert_eq!(fs.lookup(root, "é").unwrap().links(), Links::Alias(inode));
            let store = fs.lookup(root, LINK_STORE_NAME).unwrap();
            let body = fs.lookup(store.stream, &std::format!("{inode:016X}")).unwrap();
            assert_eq!(body.links(), Links::Backing(2));
            assert_eq!(fs.read(body, 512, &mut target[..1]), Ok(1));
            assert_eq!(target[0], 0x77);
        }
    }
    for (flushes, operation) in [
        (0, Operation::Create),
        (1, Operation::Create),
        (2, Operation::Create),
        (3, Operation::Create),
        (4, Operation::Create),
        (5, Operation::Create),
        (12, Operation::Create),
        (0, Operation::Write),
        (12, Operation::Write),
        (12, Operation::Resize),
        (12, Operation::Unlink),
    ] {
        sectors.borrow_mut().0.clone_from(&before);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"legacy").unwrap();
        let old = export.walk(parent, b"old").unwrap();
        let inode = export.stat(old).st_ino;
        let result = match operation {
            Operation::Create => export
                .create(parent, request(b"new", Some(crate::O_RDWR)))
                .map(|_| ()),
            Operation::Write => {
                export.open(old, crate::O_RDWR).unwrap();
                assert_eq!(sectors.borrow().0, before);
                let beyond_volume = u64::from(capacity) * 512;
                for offset in [beyond_volume, u64::MAX] {
                    assert_eq!(export.write(old, offset, b"x"), Err(crate::EFBIG));
                    assert!(sectors.borrow().0 == before, "an oversized write changed the image");
                }
                assert_eq!(
                    export.setattr(old, SetAttributes {
                        size: Some(beyond_volume),
                        ..SetAttributes::default()
                    }, None),
                    Err(crate::EFBIG)
                );
                assert!(sectors.borrow().0 == before, "an oversized truncate changed the image");
                assert_eq!(export.write(old, 0, b""), Ok(0));
                assert!(sectors.borrow().0 == before, "an empty write changed the image");
                assert_eq!(
                    export.setattr(old, SetAttributes {
                        size: Some(0),
                        ..SetAttributes::default()
                    }, None),
                    Ok(())
                );
                assert!(sectors.borrow().0 == before, "an unchanged size changed the image");
                assert_eq!(export.open(old, crate::O_RDWR | crate::O_TRUNC), Ok(()));
                assert!(sectors.borrow().0 == before, "truncating an empty file changed the image");
                export
                    .write(old, 0, b"data")
                    .map(|written| assert_eq!(written, 4))
            }
            Operation::Resize => export.setattr(
                old,
                SetAttributes {
                    size: Some(3),
                    ..SetAttributes::default()
                },
                None,
            ),
            Operation::Unlink => {
                export.retain(old);
                let result = export.unlink(parent, b"old", false);
                assert_eq!(export.stat(old).st_nlink, 0);
                assert_eq!(export.read(old, 0, &mut [0]), Ok(0));
                export.release(old);
                result
            }
        };
        let completed = flushes == 12;
        assert_eq!(result, if completed { Ok(()) } else { Err(EIO) }, "flushes={flushes}");
        if operation != Operation::Unlink {
            assert_eq!(export.walk(parent, b"old"), Ok(old));
            assert_eq!(export.stat(old).st_ino, inode);
        }
        drop(export);

        let snapshot = sectors.borrow().0.clone();
        assert_eq!(snapshot[old_sector], before[old_sector]);
        let mut remount = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
        let directory = remount.lookup(remount.root(), "legacy").unwrap();
        assert_eq!(directory.offset, 448);
        assert!(directory.next_offset > 512);
        let suffix = &records[parent_offset + 64..parent_offset + parent_size];
        let mut preserved = [0; 512];
        assert_eq!(
            remount.volume.read(remount.root(), 512, &mut preserved[..suffix.len()]),
            Ok(suffix.len())
        );
        assert_eq!(&preserved[..suffix.len()], suffix);
        let updated = directory.stream;
        assert_eq!(updated.first_cluster, first_cluster);
        assert_eq!(updated.contiguous, flushes < 3, "flushes={flushes}");
        let old = remount.lookup(updated, "old");
        if operation == Operation::Unlink {
            assert_eq!(old, Err(crate::ENOENT));
        } else {
            let old = old.unwrap();
            let mut buffer = [0xff; 4];
            let count = remount.read(old, 0, &mut buffer).unwrap();
            if operation == Operation::Write && completed {
                assert_eq!(&buffer[..count], b"data");
            } else if operation == Operation::Resize {
                assert_eq!(&buffer[..count], b"\0\0\0");
            } else {
                assert_eq!(count, 0);
            }
        }
        assert_eq!(
            remount.lookup(updated, "new").is_ok(),
            operation == Operation::Create && completed
        );
    }
}

#[test]
fn texfat_prepares_contiguous_ancestors_in_order_before_rename() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (mut disk, heap) = writable_texfat_sample();
    let dir_record = |name: &[u8], first_cluster: u32| {
        let mut record = [0; 96];
        record[..2].copy_from_slice(&[0x85, 2]);
        put16(&mut record, 4, 0x10);
        record[32..34].copy_from_slice(&[0xc0, 3]);
        record[35] = name.len() as u8;
        put16(
            &mut record,
            36,
            sum16(name.iter().flat_map(|byte| [byte.to_ascii_uppercase(), 0])),
        );
        put64(&mut record, 40, 1024);
        put32(&mut record, 52, first_cluster);
        put64(&mut record, 56, 1024);
        record[64] = 0xc1;
        for (field, &byte) in record[66..].chunks_exact_mut(2).zip(name) {
            field[0] = byte;
        }
        seal_primary_set(&mut record);
        record
    };
    for cluster in [30, 31, 40, 41, 50, 51] {
        let index = cluster - 2;
        disk.0[heap + 1][index / 8] |= 1 << (index % 8);
    }
    disk.0[heap + 7][160..256].copy_from_slice(&dir_record(b"outer", 30));
    for record in disk.0[heap + 28].chunks_exact_mut(32) {
        record[0] = 1;
    }
    disk.0[heap + 28][..96].copy_from_slice(&dir_record(b"empty", 50));
    disk.0[heap + 29][..96].copy_from_slice(&dir_record(b"inner", 40));
    let mut existing = dir_record(b"exists", 0);
    put16(&mut existing, 4, 0x20);
    existing[33] = 1;
    existing[40..64].fill(0);
    seal_primary_set(&mut existing);
    disk.0[heap + 38][..96].copy_from_slice(&existing);
    disk.0[heap + 39][0] = 0xff;
    let before = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];

    for (flushes, stable) in [
        (0, false),
        (1, false),
        (2, false),
        (3, false),
        (8, false),
        (10, false),
        (1, true),
        (2, true),
        (3, true),
        (5, true),
        (6, true),
        (11, true),
        (13, true),
    ] {
        let mut starting = before.clone();
        if stable {
            let original = starting[heap + 7];
            starting[heap][96..192].copy_from_slice(&original[160..256]);
            starting[heap + 7][160] = 0;
        }
        sectors.borrow_mut().0 = starting;
        let completed = flushes == if stable { 13 } else { 10 };
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let outer = export.walk(root, b"outer").unwrap();
        let inner = export.walk(outer, b"inner").unwrap();
        if !stable && completed {
            assert_eq!(
                export.rename((root, "é".as_bytes()), (outer, b"inner")),
                Err(crate::EISDIR)
            );
            assert!(sectors.borrow().0 == before, "the rejected rename changed the image");
            assert_eq!(
                export.rename((outer, b"empty"), (inner, b"exists")),
                Err(crate::ENOTDIR)
            );
            assert_eq!(
                export.rename((outer, b"empty"), (outer, b"inner")),
                Err(crate::ENOTEMPTY)
            );
            assert!(sectors.borrow().0 == before, "the rejected replacements changed the image");
            assert_eq!(export.unlink(outer, b"inner", false), Err(crate::EISDIR));
            assert_eq!(export.unlink(inner, b"exists", true), Err(crate::ENOTDIR));
            assert_eq!(export.unlink(outer, b"inner", true), Err(crate::ENOTEMPTY));
            assert!(sectors.borrow().0 == before, "a rejected removal changed the image");
            let request = Create {
                name: b"bad?",
                mode: 0o644,
                gid: 0,
                flags: Some(crate::O_RDWR),
            };
            assert_eq!(export.create(inner, request), Err(crate::EINVAL));
            assert!(sectors.borrow().0 == before, "an invalid create changed the image");
            assert_eq!(
                export.symlink(inner, b"EXISTS", b"target", 0),
                Err(crate::EEXIST)
            );
            assert!(sectors.borrow().0 == before, "an existing name changed the image");
            for (name, target) in [
                (b"link".as_slice(), b"".as_slice()),
                (b"link".as_slice(), b"nul\0target".as_slice()),
                (b"bad?".as_slice(), b"target".as_slice()),
            ] {
                assert_eq!(export.symlink(inner, name, target, 0), Err(crate::EINVAL));
                assert!(sectors.borrow().0 == before, "an invalid symlink changed the image");
            }
        }
        let name = "é".as_bytes();
        let file = export.walk(root, name).unwrap();
        assert_eq!(
            export.rename((root, name), (inner, b"moved")),
            if completed { Ok(()) } else { Err(EIO) }
        );
        if completed {
            assert_eq!(export.walk(inner, b"moved"), Ok(file));
        } else {
            assert_eq!(export.walk(root, name), Ok(file));
        }
        drop(export);
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let outer = fs.lookup(fs.root(), "outer").unwrap().stream;
        let inner = fs.lookup(outer, "inner").unwrap().stream;
        assert_eq!(fs.lookup(inner, "exists").unwrap().stream.data_length, 0);
        assert_eq!(outer.first_cluster, 30);
        assert_eq!(inner.first_cluster, 40);
        assert_eq!(outer.contiguous, flushes <= if stable { 2 } else { 0 });
        assert_eq!(inner.contiguous, flushes <= if stable { 5 } else { 2 });
        assert_eq!(fs.lookup(fs.root(), "é").is_ok(), !completed);
        assert_eq!(fs.lookup(inner, "moved").is_ok(), completed);
    }
}

#[test]
fn texfat_writes_a_first_cluster_file_without_exposing_partial_data() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::Timespec;

    for (start, clock, no_space) in [
        (96, false, false),
        (448, false, false),
        (448, true, false),
        (480, true, false),
        (480, true, true),
    ] {
        for flushes in [0, 1, 2, 3, 4, 5, 8, 10] {
            let (mut disk, heap) = writable_texfat_sample();
            let entry_sector = disk.0[heap + 7];
            disk.0[heap + 7].fill(0);
            if start == 96 {
                disk.0[heap][96..288].copy_from_slice(&entry_sector[..192]);
            } else {
                let in_first = 512 - start;
                disk.0[heap][start..].copy_from_slice(&entry_sector[..in_first]);
                disk.0[heap + 7][..160 - in_first].copy_from_slice(&entry_sector[in_first..160]);
            }
            if no_space {
                for offset in [224, 352, 448] {
                    let padding = &mut disk.0[heap][offset..offset + 32];
                    padding[0] = 0xa1;
                    seal_primary_set(padding);
                }
            }
            let original = disk.0.clone();
            let second = disk.0[heap + 7];
            let sectors = Rc::new(RefCell::new(disk));
            let device = WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(flushes),
            };
            let capacity = device.capacity();
            let mut upcase = Box::new([0; 65536]);
            let mut claimed = [0; 1024];
            let mut stack = [RepairCursor::new(); 4];
            let mut fs = Filesystem::mount(device, 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            if clock {
                fs = fs.with_clock(|| Ok(Timespec::new(1_700_000_000, 0)));
            }
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let file = export.walk(root, "é".as_bytes()).unwrap();
            let inode = export.stat(file).st_ino;
            assert_ne!(export.stat(file).st_mode & 0o200, 0);
            assert_eq!(export.open(file, crate::O_RDWR), Ok(()), "start={start}");
            assert_eq!(sectors.borrow().0, original);
            if no_space {
                assert_eq!(export.write(file, 510, b"WXYZ"), Err(crate::ENOTSUP));
                assert_eq!(sectors.borrow().0, original);
                continue;
            }
            if clock {
                assert_eq!(
                    export.write(file, 510, b"WXYZ"),
                    if flushes == 10 { Ok(4) } else { Err(EIO) }
                );
                assert_eq!(export.walk(root, "é".as_bytes()), Ok(file));
                assert_eq!(export.stat(file).st_ino, inode);
                drop(export);
                let disk = Disk(sectors.borrow().0.clone());
                let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
                let file = fs.lookup(fs.root(), "é").unwrap();
                let mut data = [0; 4];
                assert_eq!(fs.read(file, 510, &mut data), Ok(4));
                assert_eq!(data, if flushes >= 8 { *b"WXYZ" } else { [0x55, 0x55, 0x77, 0] });
                assert_eq!(
                    file.change_time(),
                    if flushes >= 8 { Timespec::new(1_700_000_000, 0) } else { Timespec::default() }
                );
                continue;
            }
            assert_eq!(
                export.write(file, 510, b"WXYZ"),
                if flushes >= 5 { Ok(4) } else { Err(EIO) }
            );
            assert_eq!(export.stat(file).st_ino, inode);
            assert_eq!(export.stat(file).st_size, 600);
            if flushes == 10 {
                export
                    .setattr(
                        file,
                        SetAttributes {
                            size: Some(0),
                            ..Default::default()
                        },
                        None,
                    )
                    .unwrap();
            }
            drop(export);

            let disk = Disk(sectors.borrow().0.clone());
            if start != 96 {
                assert_eq!(disk.0[heap + 7], second);
            }
            assert_eq!(
                disk.0[0][106] & 2,
                if (1..4).contains(&flushes) { 2 } else { 0 }
            );
            let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
            let file = fs.lookup(fs.root(), "é").unwrap();
            let mut buffer = [0; 4];
            let length = fs.read(file, 510, &mut buffer).unwrap();
            let expected: &[u8] = match flushes {
                0 | 1 => &[0x55, 0x55, 0x77, 0],
                10 => b"",
                _ => b"WXYZ",
            };
            assert_eq!(&buffer[..length], expected);
            assert_eq!(fs.cluster_allocated(5), Ok(flushes < 4));
            if flushes != 10 {
                assert_eq!(fs.read(file, 0, &mut buffer), Ok(4));
                assert_eq!(buffer, [0x55; 4]);
            }
        }
    }
}

#[test]
fn texfat_data_updates_add_ctime_when_the_original_set_cannot_grow() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::Timespec;

    for separators in [1, 5] {
        for resize in [false, true] {
            for flushes in [0, 1, 2, 3, 4, 5, 6, 10] {
                let (mut disk, heap) = writable_texfat_sample();
                let records = disk.0[heap + 7];
                let source = &mut disk.0[heap][96..224];
                source.copy_from_slice(&records[..128]);
                source[1] = 3;
                seal_primary_set(source);
                disk.0[heap + 7].fill(0);
                for index in 0..separators {
                    let start = 224 + index * 32;
                    let padding = &mut disk.0[heap][start..start + 32];
                    padding[0] = 0xa1;
                    seal_primary_set(padding);
                }
                if separators == 1 {
                    let live_tail = &mut disk.0[heap + 7][..32];
                    live_tail[0] = 0xa1;
                    seal_primary_set(live_tail);
                } else {
                    disk.0[heap][224 + separators * 32] = 0;
                }
                let sectors = Rc::new(RefCell::new(disk));
                let device = WritableDisk {
                    sectors: sectors.clone(),
                    flushes_left: Cell::new(flushes),
                };
                let capacity = device.capacity();
                let mut upcase = Box::new([0; 65536]);
                let mut claimed = [0; 1024];
                let mut stack = [RepairCursor::new(); 4];
                let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
                    .unwrap()
                    .with_clock(|| Ok(Timespec::new(1_700_000_000, 0)))
                    .with_texfat_workspace(&mut claimed, &mut stack);
                let mut nodes = Box::new(ExfatNodes::new());
                let mut export = ExfatExport::new(fs, &mut nodes);
                let root = export.attach(b"root", 0, b"").unwrap();
                let name = "é".as_bytes();
                let file = export.walk(root, name).unwrap();
                let qid = export.qid(file);
                let result = if resize {
                    let request = SetAttributes { size: Some(580), ..Default::default() };
                    export.setattr(file, request, None)
                } else {
                    export.write(file, 510, b"WXYZ").map(|_| ())
                };
                let (visible, complete) = match (separators, resize) {
                    (1, true) => (1, 3),
                    (1, false) => (2, 5),
                    _ => (5, 6),
                };
                assert_eq!(result, if flushes >= complete { Ok(()) } else { Err(EIO) });
                assert_eq!(export.walk(root, name), Ok(file));
                assert_eq!(export.qid(file), qid);
                drop(export);

                let disk = Disk(sectors.borrow().0.clone());
                let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
                let entry = fs.lookup(fs.root(), "é").unwrap();
                let published = flushes >= visible;
                assert_eq!(entry.ctime, published.then_some(Timespec::new(1_700_000_000, 0)));
                assert_eq!(entry.stream.data_length, if published && resize { 580 } else { 600 });
                let mut data = [0; 4];
                assert_eq!(fs.read(entry, 510, &mut data), Ok(4));
                assert_eq!(data, if published && !resize { *b"WXYZ" } else { [0x55, 0x55, 0x77, 0] });
            }
        }
    }
}

#[test]
fn texfat_resizes_a_first_cluster_file_on_a_full_volume() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};

    for (flushes, length) in [
        (0, 513),
        (1, 513),
        (3, 513),
        (6, 513),
        (0, 512),
        (1, 512),
        (2, 512),
        (3, 512),
        (4, 512),
        (4, 0),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let mut entry: [u8; 160] = disk.0[heap + 7][..160].try_into().unwrap();
        put64(&mut entry, 40, 600);
        seal_primary_set(&mut entry);
        disk.0[heap][96..256].copy_from_slice(&entry);
        disk.0[heap][256] = 0;
        disk.0[heap + 1].fill(0xff);
        let before = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        let resize = |size| SetAttributes {
            size: Some(size),
            ..Default::default()
        };
        assert_eq!(export.stat_fs(root).unwrap().blocks_free, 0);
        let release = length < 513;
        let success = if release { flushes >= 4 } else { flushes >= 3 };
        assert_eq!(
            export.setattr(file, resize(length), None),
            if success { Ok(()) } else { Err(EIO) }
        );
        if flushes == 6 && !release {
            export.setattr(file, resize(600), None).unwrap();
        }
        drop(export);

        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(
            disk.0[0][106] & 3,
            if flushes < 3 { 2 } else { u8::from(release) }
        );
        if !release {
            assert_eq!(disk.0[1..heap], before[1..heap]);
            assert_eq!(disk.0[heap + 1..], before[heap + 1..]);
        }
        assert_eq!(disk.0[heap + 3], before[heap + 3]);
        assert_eq!(disk.0[heap + 5], before[heap + 5]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let file = fs.lookup(fs.root(), "é").unwrap();
        assert_eq!(file.stream.first_cluster, if length == 0 { 0 } else { 5 });
        assert_eq!(
            fs.free_clusters(),
            Ok(if release && flushes >= 3 {
                if length == 0 {
                    2
                } else {
                    1
                }
            } else {
                0
            })
        );
        let mut bytes = [0xff; 4];
        let len = fs.read(file, 512, &mut bytes).unwrap();
        let expected: &[u8] = match (flushes, release) {
            (0, _) => &[0x77; 4],
            (6, false) => &[0x77, 0, 0, 0],
            (_, true) => &[],
            _ => &[0x77],
        };
        assert_eq!(&bytes[..len], expected);
    }
}

#[test]
fn texfat_initializes_a_first_cluster_file_tail_on_a_full_volume() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    for flushes in [0, 1, 2, 4] {
        let (mut disk, heap) = writable_texfat_sample();
        let entry_sector = disk.0[heap + 7];
        disk.0[heap][96..288].copy_from_slice(&entry_sector[..192]);
        disk.0[heap][256] = 0;
        disk.0[heap + 1].fill(0xff);
        let active = disk.0[0][106] & 1;
        let before = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        assert_eq!(export.stat_fs(root).unwrap().blocks_free, 0);
        assert_eq!(
            export.write(file, 597, b"XY"),
            if flushes == 4 { Ok(2) } else { Err(EIO) }
        );
        drop(export);
        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(disk.0[0][106] & 1, active);
        assert_eq!(disk.0[1..heap], before[1..heap]);
        assert_eq!(disk.0[heap + 1], before[heap + 1]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let file = fs.lookup(fs.root(), "é").unwrap();
        assert_eq!(file.stream.first_cluster, 5);
        let mut bytes = [0xff; 4];
        assert_eq!(fs.read(file, 596, &mut bytes), Ok(4));
        assert_eq!(&bytes, if flushes >= 2 { b"\0XY\0" } else { b"\0\0\0\0" });
    }
}

#[test]
fn texfat_grows_a_first_cluster_file_with_only_one_free_cluster() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};

    for (flushes, contiguous, write) in [
        (0, true, false),
        (1, true, false),
        (2, true, false),
        (5, true, false),
        (4, false, false),
        (8, false, false),
        (1, true, true),
        (5, true, true),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let mut entry: [u8; 160] = disk.0[heap + 7][..160].try_into().unwrap();
        entry[33] = if contiguous { 3 } else { 1 };
        put64(&mut entry, 40, 512);
        put64(&mut entry, 56, 512);
        seal_primary_set(&mut entry);
        disk.0[heap][96..256].copy_from_slice(&entry);
        disk.0[heap][256] = 0;
        put32(&mut disk.0[24], 5 * 4, u32::MAX);
        disk.0[heap + 1].fill(0xff);
        let last_free = 30;
        let index = (last_free - 2) as usize;
        disk.0[heap + 1][index / 8] &= !(1 << (index % 8));
        let original_data = disk.0[heap + 3];
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = [0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        assert_eq!(export.stat_fs(root).unwrap().blocks_free, 1);
        let elapsed = flushes - if contiguous { 0 } else { 3 };
        let result = if write {
            export.write(file, 697, b"XYZ").map(|n| assert_eq!(n, 3))
        } else {
            export.setattr(
                file,
                SetAttributes {
                    size: Some(700),
                    ..Default::default()
                },
                None,
            )
        };
        assert_eq!(result, if elapsed >= 5 { Ok(()) } else { Err(EIO) });
        drop(export);
        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(disk.0[heap + 3], original_data);
        assert_eq!(
            disk.0[0][106] & 2,
            if (1..4).contains(&elapsed) { 2 } else { 0 }
        );
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
        let file = fs.lookup(fs.root(), "é").unwrap();
        assert_eq!(file.stream.first_cluster, 5);
        assert_eq!(
            file.stream.data_length,
            if elapsed >= 2 { 700 } else { 512 }
        );
        assert_eq!(fs.free_clusters(), Ok(u32::from(elapsed == 0)));
        let mut bytes = [0xff; 4];
        assert_eq!(fs.read(file, 0, &mut bytes), Ok(4));
        assert_eq!(bytes, [0x55; 4]);
        if elapsed >= 2 {
            assert_eq!(fs.volume.cluster_at(file.stream, 1), Ok(last_free));
            assert_eq!(fs.read(file, 512, &mut bytes), Ok(4));
            assert_eq!(bytes, [0; 4]);
            assert_eq!(fs.read(file, 696, &mut bytes), Ok(4));
            assert_eq!(&bytes, if write { b"\0XYZ" } else { b"\0\0\0\0" });
        }
    }
}

#[test]
fn texfat_unlink_keeps_open_data_until_reclaim_and_tracks_uncertain_publication() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    #[derive(Clone, Copy)]
    enum Layout {
        Copied,
        Inline,
        Split,
        SplitWithNeighbor,
    }
    use Layout::*;

    for (flushes, layout, pinned) in [
        (0, Copied, true),
        (1, Copied, true),
        (6, Copied, true),
        (0, Inline, true),
        (1, Inline, true),
        (2, Inline, true),
        (7, Inline, true),
        (1, Inline, false),
        (3, Inline, false),
        (0, Split, true),
        (1, Split, true),
        (2, Split, true),
        (7, Split, true),
        (3, Split, false),
        (7, SplitWithNeighbor, false),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let entry_sector = disk.0[heap + 7];
        match layout {
            Copied => (),
            Inline => {
                disk.0[heap][96..288].copy_from_slice(&entry_sector[..192]);
                disk.0[heap + 7].fill(0);
            }
            Split | SplitWithNeighbor => {
                disk.0[heap][416..].copy_from_slice(&entry_sector[..96]);
                disk.0[heap + 7].fill(0);
                disk.0[heap + 7][..64].copy_from_slice(&entry_sector[96..160]);
                if matches!(layout, SplitWithNeighbor) {
                    let neighbor = &mut disk.0[heap + 7][64..160];
                    neighbor.copy_from_slice(&entry_sector[..96]);
                    neighbor[1] = 2;
                    neighbor[33] = 1;
                    put16(neighbor, 36, sum16("K".encode_utf16().flat_map(u16::to_le_bytes)));
                    neighbor[40..64].fill(0);
                    put16(neighbor, 66, u16::from(b'k'));
                    seal_primary_set(neighbor);
                }
            }
        }
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let name = "é".as_bytes();
        let file = export.walk(root, name).unwrap();
        if matches!(layout, SplitWithNeighbor) {
            let neighbor = export.walk(root, b"k").unwrap();
            assert_eq!(export.unlink(root, name, false), Err(crate::ENOTSUP));
            assert_eq!(export.walk(root, name), Ok(file));
            assert_eq!(export.walk(root, b"k"), Ok(neighbor));
            assert_eq!(sectors.borrow().0, original);
            continue;
        }
        let stable = !matches!(layout, Copied);
        if pinned {
            export.retain(file);
        }
        let success = flushes
            >= if stable && !pinned {
                3
            } else if stable {
                7
            } else {
                6
            };
        let removed = flushes != 0;
        let switched = flushes >= if stable { 2 } else { 1 };
        assert_eq!(
            export.unlink(root, name, false),
            if success { Ok(()) } else { Err(EIO) }
        );
        if pinned {
            assert_eq!(export.stat(file).st_nlink, u32::from(!removed));
            let mut bytes = [0];
            assert_eq!(export.read(file, 512, &mut bytes), Ok(1));
            assert_eq!(bytes, [0x77]);
            if success {
                assert_eq!(export.write(file, 512, b"z"), Ok(1));
                assert_eq!(export.read(file, 512, &mut bytes), Ok(1));
                assert_eq!(bytes, [b'z']);
            }
            export.release(file);
        }
        if removed {
            assert_eq!(export.walk(root, name), Err(crate::ENOENT));
        } else {
            assert_eq!(export.walk(root, name), Ok(file));
        }

        let disk = Disk(sectors.borrow().0.clone());
        if matches!(layout, Split) {
            assert_eq!(disk.0[heap + 7], original[heap + 7]);
            assert_eq!(disk.0[heap][416], if removed { 0 } else { 0x85 });
        }
        assert_eq!(
            disk.0[0][106] & 3,
            u8::from(switched) | (u8::from(!success && (stable || removed)) << 1)
        );
        let mut table = Box::new([0; 65536]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
        if removed {
            assert_eq!(fs.lookup(fs.root(), "é"), Err(crate::ENOENT));
        }
        assert_eq!(fs.cluster_allocated(5), Ok(!success));
        assert_eq!(fs.cluster_allocated(7), Ok(!success));
        if matches!(layout, Split) && success {
            drop(fs);
            let device = WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(12),
            };
            let fs = Filesystem::mount(device, 0, capacity, &mut table)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let recreated = export
                .create(root, Create {
                    name,
                    mode: 0o644,
                    flags: Some(crate::O_RDWR),
                    gid: 0,
                })
                .unwrap();
            assert_eq!(export.walk(root, name), Ok(recreated));
            assert_eq!(export.read(recreated, 0, &mut [0]), Ok(0));
        }
    }
}

#[test]
fn texfat_renames_and_unlinks_a_first_cluster_child_and_updates_its_directory() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};
    use crate::stat::Timespec;

    let (disk, _) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];
    {
        let fs = Filesystem::mount(device(8), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let nested = export
            .create(
                root,
                Create {
                    name: b"nested",
                    mode: 0o755,
                    gid: 0,
                    flags: None,
                },
            )
            .unwrap();
        export
            .rename((root, "é".as_bytes()), (nested, b"child"))
            .unwrap();
    }
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "nested").unwrap().stream;
        let child = fs.lookup(parent, "child").unwrap();
        assert_eq!(child.offset, 512);
        let first = fs.volume.cluster_lba(parent.first_cluster) as usize;
        let second = fs.volume.cluster_at(parent, 1).unwrap();
        let second = fs.volume.cluster_lba(second) as usize;
        let mut disk = sectors.borrow_mut();
        let records = disk.0[second];
        let len = (child.next_offset - child.offset) as usize;
        disk.0[first][..len].copy_from_slice(&records[..len]);
        disk.0[first][len] = 0;
        disk.0[second][0] = 0;
    }
    let before = sectors.borrow().0.clone();
    let now = Timespec::new(1_700_000_000, 0);
    for flushes in [0, 1, 2, 5] {
        sectors.borrow_mut().0.clone_from(&before);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"nested").unwrap();
        let old_mtime = export.stat(parent).st_mtim;
        assert_ne!(old_mtime, now);
        let child = export.walk(parent, b"child").unwrap();
        export.retain(child);
        assert_eq!(
            export.unlink(parent, b"child", false),
            if flushes == 5 { Ok(()) } else { Err(EIO) }
        );
        assert_eq!(
            export.stat(parent).st_mtim,
            if flushes >= 2 { now } else { old_mtime }
        );
        assert_eq!(export.stat(child).st_nlink, u32::from(flushes == 0));
        assert_eq!(export.walk(parent, b"child").is_ok(), flushes == 0);
        let mut data = [0];
        assert_eq!(export.read(child, 512, &mut data), Ok(1));
        assert_eq!(data, [0x77]);
        export.release(child);
        drop(export);

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "nested").unwrap();
        assert_eq!(
            parent.times()[1],
            if flushes >= 2 { now } else { old_mtime }
        );
        assert_eq!(fs.lookup(parent.stream, "child").is_ok(), flushes == 0);
        assert_eq!(fs.cluster_allocated(5), Ok(flushes != 5));
        assert_eq!(fs.cluster_allocated(7), Ok(flushes != 5));
    }
    for flushes in [0, 1, 2, 5] {
        sectors.borrow_mut().0.clone_from(&before);
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(|| Ok(Timespec::new(1_700_000_000, 0)))
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let parent = export.walk(root, b"nested").unwrap();
        let old_mtime = export.stat(parent).st_mtim;
        let child = export.walk(parent, b"child").unwrap();
        let inode = export.stat(child).st_ino;
        assert_eq!(
            export.rename((parent, b"child"), (parent, b"renamed")),
            if flushes == 5 { Ok(()) } else { Err(EIO) }
        );
        let (visible, absent) = if flushes == 0 {
            ("child", "renamed")
        } else {
            ("renamed", "child")
        };
        let mtime = if flushes >= 2 { now } else { old_mtime };
        assert_eq!(export.stat(parent).st_mtim, mtime);
        assert_eq!(export.walk(parent, visible.as_bytes()), Ok(child));
        assert_eq!(export.walk(parent, absent.as_bytes()), Err(crate::ENOENT));
        assert_eq!(export.stat(child).st_ino, inode);
        let mut data = [0];
        assert_eq!(export.read(child, 512, &mut data), Ok(1));
        assert_eq!(data, [0x77]);
        drop(export);

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let parent = fs.lookup(fs.root(), "nested").unwrap();
        assert_eq!(parent.times()[1], mtime);
        assert_eq!(fs.lookup(parent.stream, visible).unwrap().offset, 0);
        assert_eq!(fs.lookup(parent.stream, absent), Err(crate::ENOENT));
        assert_eq!(fs.cluster_allocated(5), Ok(true));
        assert_eq!(fs.cluster_allocated(7), Ok(true));
    }
}

#[test]
fn texfat_rename_moves_the_source_and_keeps_open_replaced_data_across_publication() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    for flushes in [6, 7, 14] {
        let (disk, _) = writable_texfat_sample();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let directory = export
            .create(
                root,
                Create {
                    name: b"to",
                    mode: 0o755,
                    gid: 0,
                    flags: None,
                },
            )
            .unwrap();
        let replaced = export
            .create(
                directory,
                Create {
                    name: b"target",
                    mode: 0o644,
                    gid: 0,
                    flags: Some(crate::O_RDWR),
                },
            )
            .unwrap();
        assert_eq!(export.write(replaced, 0, b"R"), Ok(1));
        let source = export.walk(root, "é".as_bytes()).unwrap();
        export.retain(source);
        export.retain(replaced);
        let original_inode = export.stat(source).st_ino;
        assert_eq!(
            export.rename((root, "é".as_bytes()), (directory, b"target")),
            if flushes == 14 { Ok(()) } else { Err(EIO) }
        );
        let published = flushes != 6;
        assert_eq!(export.stat(source).st_ino, original_inode);
        assert_eq!(export.stat(replaced).st_nlink, u32::from(!published));
        assert_eq!(
            export.walk(directory, b"target"),
            Ok(if published { source } else { replaced })
        );
        assert_eq!(
            export.walk(root, "é".as_bytes()),
            if published {
                Err(crate::ENOENT)
            } else {
                Ok(source)
            }
        );
        let mut data = [0];
        assert_eq!(export.read(replaced, 0, &mut data), Ok(1));
        assert_eq!(data, *b"R");
        export.release(replaced);
        export.release(source);
        if flushes == 14 {
            let outside = export
                .create(
                    root,
                    Create {
                        name: b"outside",
                        mode: 0o755,
                        gid: 0,
                        flags: None,
                    },
                )
                .unwrap();
            export.rename((root, b"to"), (outside, b"moved")).unwrap();
            assert_eq!(export.walk(root, b"to"), Err(crate::ENOENT));
            assert_eq!(export.walk(outside, b"moved"), Ok(directory));
            assert_eq!(export.walk(directory, b".."), Ok(outside));
        }

        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(disk.0[0][106] & 2, if flushes == 7 { 2 } else { 0 });
        let mut table = Box::new([0; 65536]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
        let directory = if flushes == 14 {
            let outside = fs.lookup(fs.root(), "outside").unwrap();
            fs.lookup(outside.stream, "moved").unwrap()
        } else {
            fs.lookup(fs.root(), "to").unwrap()
        };
        let target = fs.lookup(directory.stream, "target").unwrap();
        assert_eq!(fs.read(target, 0, &mut data), Ok(1));
        assert_eq!(data, [if published { 0x55 } else { b'R' }]);
        assert_eq!(fs.lookup(fs.root(), "é").is_ok(), !published);
    }
}

#[test]
fn texfat_moves_a_split_last_entry_without_losing_its_source_name() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, heap) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut table = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 4];
    let request = |name, flags| Create { name, flags, mode: 0o755, gid: 0 };
    {
        let fs = Filesystem::mount(device(20), 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let to = export.create(root, request(b"to", None)).unwrap();
        let target = export.create(to, request(b"target", Some(crate::O_RDWR))).unwrap();
        assert_eq!(export.write(target, 0, b"R"), Ok(1));
    }
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut table).unwrap();
        let root = fs.root();
        let source = fs.lookup(root, "é").unwrap();
        let to = fs.lookup(root, "to").unwrap();
        let second = fs.volume.cluster_at(root, 1).unwrap();
        let second = fs.volume.cluster_lba(second) as usize;
        let mut disk = sectors.borrow_mut();
        let records = disk.0[second];
        let to_start = to.offset as usize % 512;
        let to_size = (to.next_offset - to.offset) as usize;
        assert_eq!(source.offset, 512);
        assert_eq!(source.next_offset - source.offset, 160);
        assert_eq!(to.offset / 512, 1);
        disk.0[heap][96..96 + to_size].copy_from_slice(&records[to_start..to_start + to_size]);
        disk.0[heap][416..].copy_from_slice(&records[..96]);
        disk.0[second].fill(0);
        disk.0[second][..64].copy_from_slice(&records[96..160]);
    }
    let before = sectors.borrow().0.clone();
    for (padding, flushes, offset) in [
        (None, 0, 416),
        (None, 1, 224),
        (None, 3, 224),
        (None, 5, 512),
        (None, 24, 0),
        (Some(288), 0, 416),
        (Some(288), 1, 320),
        (Some(288), 3, 320),
        (Some(288), 5, 512),
        (Some(288), 24, 0),
        (Some(320), 24, 416),
    ] {
        sectors.borrow_mut().0.clone_from(&before);
        let padding_record = padding.map(|offset| {
            let mut record = [0; 32];
            record[0] = 0xa1;
            seal_primary_set(&mut record);
            sectors.borrow_mut().0[heap][offset..offset + 32].copy_from_slice(&record);
            (offset, record)
        });
        let fs = Filesystem::mount(device(flushes), 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let to = export.walk(root, b"to").unwrap();
        let source = export.walk(root, "é".as_bytes()).unwrap();
        let target = export.walk(to, b"target").unwrap();
        let inode = export.stat(source).st_ino;
        if padding.is_none() && flushes == 24 {
            for name in [b"bad?".as_slice(), b"".as_slice()] {
                assert_eq!(
                    export.rename((root, "é".as_bytes()), (to, name)),
                    Err(crate::EINVAL)
                );
                assert_eq!(export.walk(root, "é".as_bytes()), Ok(source));
                assert_eq!(export.walk(to, b"target"), Ok(target));
                assert!(sectors.borrow().0 == before, "an invalid rename changed the image");
            }
        }
        let fits = padding != Some(320);
        let rejected_snapshot = (!fits).then(|| sectors.borrow().0.clone());
        let committed = fits && flushes == 24;
        let expected = if !fits {
            Err(crate::ENOTSUP)
        } else if committed {
            Ok(())
        } else {
            Err(EIO)
        };
        assert_eq!(
            export.rename((root, "é".as_bytes()), (to, b"target")),
            expected,
            "padding={padding:?}, flushes={flushes}"
        );
        assert_eq!(export.stat(source).st_ino, inode);
        assert_eq!(export.walk(to, b"target"), Ok(if committed { source } else { target }));
        drop(export);
        if let Some((offset, record)) = padding_record {
            assert_eq!(sectors.borrow().0[heap][offset..offset + 32], record);
        }
        if let Some(snapshot) = rejected_snapshot {
            assert_eq!(sectors.borrow().0, snapshot);
        }

        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut table).unwrap();
        if committed {
            assert_eq!(fs.lookup(fs.root(), "é"), Err(crate::ENOENT));
        } else {
            let source = fs.lookup(fs.root(), "é").unwrap();
            assert_eq!(source.offset, offset, "flushes={flushes}");
            let mut byte = [0];
            assert_eq!(fs.read(source, 0, &mut byte), Ok(1));
            assert_eq!(byte, [0x55]);
        }
        let to = fs.lookup(fs.root(), "to").unwrap();
        let target = fs.lookup(to.stream, "target").unwrap();
        let mut byte = [0];
        assert_eq!(fs.read(target, 0, &mut byte), Ok(1));
        assert_eq!(byte, [if committed { 0x55 } else { b'R' }]);
    }
}

#[test]
fn exfat_resumes_repair_of_a_link_count_across_blocks() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let sectors = Rc::new(RefCell::new(Disk(vec![[0; 512]; 2048])));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let options = FormatOptions {
        cluster_size: Some(1024),
        ..FormatOptions::default()
    };
    format_with_options(&mut device(16), 0, capacity, 17, "", options).unwrap();
    let mut upcase = Box::new([0; 65536]);
    let inode = {
        let fs = Filesystem::mount(device(32), 0, capacity, &mut upcase).unwrap();
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let source = export
            .create(
                root,
                Create {
                    name: b"original",
                    flags: Some(crate::O_RDWR),
                    mode: 0o644,
                    gid: 0,
                },
            )
            .unwrap();
        export.link(root, source, b"alias").unwrap();
        export.qid(source).path
    };
    {
        let mut fs = Filesystem::mount(device(16), 0, capacity, &mut upcase).unwrap();
        let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap().stream;
        let backing = fs.lookup(store, &std::format!("{inode:016X}")).unwrap();
        assert_eq!(backing.offset, 0);
        let mut damaged = backing;
        damaged.unix.as_mut().unwrap().links = Links::Backing(3);
        super::mutation::store_entry_records(&mut fs.volume, store, backing, damaged).unwrap();
        let mut block = [0; 1024];
        assert_eq!(fs.volume.read(store, 0, &mut block), Ok(1024));
        block.copy_within(..backing.next_offset as usize, 480);
        for record in block[..480].chunks_exact_mut(32) {
            record[0] = 1;
        }
        fs.volume.write_bytes(store, 0, 1024, Some(&block)).unwrap();
    }
    let mut repair = |flushes| {
        repair_links(
            Volume::mount(device(flushes), 0, capacity).unwrap(),
            &mut upcase,
            &mut [0; 256],
            &mut [RepairCursor::new(); 4],
            &mut [RepairLink::default(); 8],
        )
    };
    assert_eq!(repair(1), Err(EIO));
    assert_eq!(sectors.borrow().0[0][106] & 2, 2);
    assert_eq!(repair(3), Ok(1));
    assert_eq!(repair(0), Ok(0));
    assert_eq!(
        repair_clean(
            Volume::mount(device(3), 0, capacity).unwrap(),
            &mut upcase,
            &mut [0; 256],
            &mut [RepairCursor::new(); 4],
            &mut [RepairLink::default(); 8],
        ),
        Ok(true)
    );
}

#[test]
fn texfat_repairs_link_counts_in_the_inactive_pair() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let (disk, _) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 8];
    let inode = {
        let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, "é".as_bytes()).unwrap();
        export.link(root, file, b"alias").unwrap();
        export.qid(file).path
    };
    let (stable_sector, backing_sector, backing_end) = {
        let mut fs = Filesystem::mount(device(16), 0, capacity, &mut upcase).unwrap();
        let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap().stream;
        let name = std::format!("{inode:016X}");
        let backing = fs.lookup(store, &name).unwrap();
        let mut bad_count = backing;
        bad_count.unix.as_mut().unwrap().links = Links::Backing(3);
        super::mutation::store_entry_records(&mut fs.volume, store, backing, bad_count).unwrap();
        assert_eq!(backing.offset, 512);
        let cluster = fs.volume.cluster_at(store, 1).unwrap();
        (
            fs.volume.cluster_lba(store.first_cluster) as usize,
            fs.volume.cluster_lba(cluster) as usize,
            (backing.next_offset - 512) as usize,
        )
    };
    sectors.borrow_mut().0[0][106] |= 2;
    let active = sectors.borrow().0[0][106] & 1;
    let mut repair = |flushes| {
        let volume = Volume::mount(device(flushes), 0, capacity).unwrap();
        repair_links(
            volume,
            &mut upcase,
            &mut claimed,
            &mut stack,
            &mut [RepairLink::default(); 8],
        )
    };

    let original = sectors.borrow().0.clone();
    let mut overlapping = original.clone();

    let mut first_cluster = original.clone();
    first_cluster[0][106] &= !2;
    first_cluster[stable_sector][..backing_end]
        .copy_from_slice(&original[backing_sector][..backing_end]);
    let padding = &mut first_cluster[stable_sector][backing_end..backing_end + 32];
    padding[0] = 0xa1;
    seal_primary_set(padding);
    first_cluster[stable_sector][backing_end + 32] = 0;
    first_cluster[backing_sector][0] = 0;
    sectors.borrow_mut().0.clone_from(&first_cluster);
    assert_eq!(repair(0), Err(EIO));
    assert_eq!(sectors.borrow().0[0][106] & 3, active | 2);
    assert_eq!(
        sectors.borrow().0[stable_sector],
        first_cluster[stable_sector]
    );
    sectors.borrow_mut().0.clone_from(&first_cluster);
    assert_eq!(repair(3), Ok(1));
    assert_eq!(
        sectors.borrow().0[..stable_sector],
        first_cluster[..stable_sector]
    );
    assert_eq!(
        sectors.borrow().0[stable_sector + 1..],
        first_cluster[stable_sector + 1..]
    );
    assert_eq!(
        sectors.borrow().0[stable_sector][backing_end..],
        first_cluster[stable_sector][backing_end..]
    );
    assert_eq!(repair(0), Ok(0));

    overlapping[stable_sector][480..].copy_from_slice(&original[backing_sector][..32]);
    overlapping[backing_sector][..backing_end]
        .copy_from_slice(&original[backing_sector][32..backing_end + 32]);
    sectors.borrow_mut().0.clone_from(&overlapping);
    assert_eq!(repair(0), Err(EIO));
    let interrupted = sectors.borrow().0.clone();
    assert_ne!(interrupted[stable_sector], overlapping[stable_sector]);
    assert_eq!(interrupted[backing_sector], overlapping[backing_sector]);
    assert_eq!(interrupted[0][106] & 3, active | 2);
    sectors.borrow_mut().0[stable_sector][482] ^= 1;
    let unproven = sectors.borrow().0.clone();
    assert_eq!(repair(3), Err(EIO));
    assert_eq!(sectors.borrow().0, unproven);
    sectors.borrow_mut().0 = interrupted;
    assert_eq!(repair(3), Ok(1));
    assert_eq!(sectors.borrow().0[0][106] & 3, active | 2);
    assert_eq!(repair(0), Ok(0));

    overlapping.clone_from(&original);
    let padding = &mut overlapping[backing_sector][backing_end..backing_end + 32];
    padding[0] = 0xa1;
    seal_primary_set(padding);
    sectors.borrow_mut().0.clone_from(&overlapping);
    assert_eq!(repair(2), Err(crate::ENOTSUP));
    assert_eq!(sectors.borrow().0, overlapping);

    let mut spanning_padding = [0; 64];
    spanning_padding[0] = 0xa1;
    spanning_padding[1] = 1;
    spanning_padding[32] = 0xe1;
    seal_primary_set(&mut spanning_padding);
    overlapping.clone_from(&original);
    overlapping[stable_sector][480..].copy_from_slice(&spanning_padding[..32]);
    overlapping[backing_sector].copy_within(0..backing_end + 32, 32);
    overlapping[backing_sector][..32].copy_from_slice(&spanning_padding[32..]);
    sectors.borrow_mut().0.clone_from(&overlapping);
    assert_eq!(repair(2), Err(crate::ENOTSUP));
    assert_eq!(sectors.borrow().0, overlapping);

    sectors.borrow_mut().0 = original;
    let mut stable = sectors.borrow().0[stable_sector];
    let padding = &mut stable[..32];
    padding[0] = 0xa1;
    seal_primary_set(padding);
    sectors.borrow_mut().0[stable_sector] = stable;

    assert_eq!(repair(0), Err(EIO));
    assert_eq!(sectors.borrow().0[0][106] & 3, active | 2);
    assert_eq!(repair(2), Ok(1));
    assert_eq!(sectors.borrow().0[0][106] & 3, (active ^ 1) | 2);
    assert_eq!(sectors.borrow().0[stable_sector], stable);
    assert_eq!(repair(0), Ok(0));
    let fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
    let mut nodes = Box::new(ExfatNodes::new());
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, "é".as_bytes()).unwrap();
    assert_eq!(export.walk(root, b"alias"), Ok(file));
    assert_eq!(export.stat(file).st_nlink, 2);
}

#[test]
fn texfat_links_a_first_cluster_file_with_unused_space_at_the_end() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    for (grow_root, late_marker, live_tail) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, true, true),
    ] {
        let shift = usize::from(late_marker);
        for flushes in [0, 1, 2, 3, 6, 7, 8, 10] {
            let (mut disk, heap) = writable_texfat_sample();
            let records = disk.0[heap + 7];
            disk.0[heap][96..256].copy_from_slice(&records[..160]);
            if late_marker {
                disk.0[heap + 7].fill(0);
                if live_tail {
                    let padding = &mut disk.0[heap + 7][..32];
                    padding[0] = 0xa1;
                    seal_primary_set(padding);
                }
            } else {
                disk.0[heap][256] = 0;
                disk.0[heap][288] = 0xff;
            }
            if grow_root {
                put32(&mut disk.0[24], 2 * 4, u32::MAX);
                disk.0[heap + 1][0] &= !(1 << 7);
            }
            let original = live_tail.then(|| disk.0.clone());
            let sectors = Rc::new(RefCell::new(disk));
            let device = WritableDisk {
                sectors: sectors.clone(),
                flushes_left: Cell::new(flushes),
            };
            let capacity = device.capacity();
            let mut upcase = Box::new([0; 65536]);
            let mut claimed = [0; 1024];
            let mut stack = [RepairCursor::new(); 8];
            let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let name = "é".as_bytes();
            let source = export.walk(root, name).unwrap();
            export.retain(source);
            let inode = export.stat(source).st_ino;
            let result = export.link(root, source, b"alias");
            if let Some(original) = original {
                assert_eq!(result, Err(crate::ENOTSUP));
                assert_eq!(sectors.borrow().0, original);
                continue;
            }
            assert_eq!(
                result,
                if flushes >= 8 + shift { Ok(()) } else { Err(EIO) },
                "grow root {grow_root}, late marker {late_marker}, flush budget {flushes}"
            );
            let linked = flushes >= 7 + shift;
            assert_eq!(export.walk(root, name), Ok(source));
            assert_eq!(export.walk(root, b"alias"), if linked { Ok(source) } else { Err(crate::ENOENT) });
            assert_eq!(export.stat(source).st_ino, inode);
            assert_eq!(export.stat(source).st_nlink, 1 + u32::from(linked));
            let mut data = [0];
            assert_eq!(export.read(source, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
            export.release(source);
            drop(export);

            let snapshot = sectors.borrow().0.clone();
            if late_marker {
                assert_eq!(snapshot[heap][480], u8::from(!(1..3).contains(&flushes)));
            } else {
                assert_eq!(snapshot[heap][256], u8::from(flushes >= 2));
                assert_eq!(snapshot[heap][288], if flushes >= 2 { 1 } else { 0xff });
            }
            let fs = Filesystem::mount(Disk(snapshot), 0, capacity, &mut upcase).unwrap();
            assert_eq!(fs.root().data_length, if grow_root && flushes <= shift { 512 } else { 1024 });
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let source = export.walk(root, name).unwrap();
            assert_eq!(export.walk(root, b"alias"), if linked { Ok(source) } else { Err(crate::ENOENT) });
            assert_eq!(export.stat(source).st_nlink, 1 + u32::from(linked));
            assert_eq!(export.read(source, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
        }
    }
}

#[test]
fn texfat_validates_a_hard_link_name_before_moving_a_split_source() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    let (mut disk, heap) = writable_texfat_sample();
    let records = disk.0[heap + 7];
    disk.0[heap][416..].copy_from_slice(&records[..96]);
    disk.0[heap + 7].fill(0);
    disk.0[heap + 7][..64].copy_from_slice(&records[96..160]);
    let before = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(20),
    };
    let capacity = device.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 8];
    let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
        .unwrap()
        .with_texfat_workspace(&mut claimed, &mut stack);
    let mut nodes = Box::new(ExfatNodes::new());
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let source = export.walk(root, "é".as_bytes()).unwrap();
    let inode = export.stat(source).st_ino;
    for (name, error) in [
        (b"bad?".as_slice(), crate::EINVAL),
        ([b'x'; 256].as_slice(), crate::ENAMETOOLONG),
    ] {
        assert_eq!(export.link(root, source, name), Err(error));
        assert!(sectors.borrow().0 == before, "an invalid link name changed the image");
        assert_eq!(export.stat(source).st_nlink, 1);
    }
    assert_eq!(export.link(root, source, b"alias"), Ok(()));
    assert_eq!(export.walk(root, b"alias"), Ok(source));
    assert_eq!(export.stat(source).st_ino, inode);
    assert_eq!(export.stat(source).st_nlink, 2);
    drop(export);

    let disk = Disk(sectors.borrow().0.clone());
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let root = fs.root();
    let source = fs.lookup(root, "é").unwrap();
    let alias = fs.lookup(root, "alias").unwrap();
    assert_eq!(source.links(), Links::Alias(inode));
    assert_eq!(alias.links(), Links::Alias(inode));
    let store = fs.lookup(root, LINK_STORE_NAME).unwrap();
    let body = fs.lookup(store.stream, &std::format!("{inode:016X}")).unwrap();
    assert_eq!(body.links(), Links::Backing(2));
    let mut data = [0];
    assert_eq!(fs.read(body, 512, &mut data), Ok(1));
    assert_eq!(data, [0x77]);
}

#[test]
fn texfat_updates_links_to_a_first_cluster_backing_file() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, _) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 8];
    let name = "é".as_bytes();
    let inode = {
        let fs = Filesystem::mount(device(16), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, name).unwrap();
        export.link(root, file, b"existing").unwrap();
        export.create(root, Create {
            name: b"replacement",
            mode: 0o644,
            gid: 0,
            flags: Some(crate::O_RDWR),
        }).unwrap();
        export.qid(file).path
    };
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let store = fs.lookup(fs.root(), LINK_STORE_NAME).unwrap().stream;
        let body = fs.lookup(store, &std::format!("{inode:016X}")).unwrap();
        assert_eq!(body.offset, 512);
        let first = fs.volume.cluster_lba(store.first_cluster) as usize;
        let second = fs.volume.cluster_at(store, 1).unwrap();
        let second = fs.volume.cluster_lba(second) as usize;
        let mut disk = sectors.borrow_mut();
        let records = disk.0[second];
        let len = (body.next_offset - body.offset) as usize;
        disk.0[first][..len].copy_from_slice(&records[..len]);
        disk.0[first][len] = 0;
    }
    let before = sectors.borrow().0.clone();
    for operation in ["link", "unlink", "replace"] {
        for flushes in [0, 1, 2, 3, 4, 5, 6] {
            sectors.borrow_mut().0.clone_from(&before);
            let fs = Filesystem::mount(device(flushes), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let file = export.walk(root, name).unwrap();
            export.retain(file);
            let result = match operation {
                "link" => export.link(root, file, b"added"),
                "unlink" => export.unlink(root, b"existing", false),
                _ => export.rename((root, b"replacement"), (root, b"existing")),
            };
            assert_eq!(result, if flushes == 6 { Ok(()) } else { Err(EIO) });
            let expected = if flushes < 5 { 2 } else if operation == "link" { 3 } else { 1 };
            assert_eq!(export.stat(file).st_nlink, expected);
            assert_eq!(export.walk(root, name), Ok(file));
            assert_eq!(export.qid(file).path, inode);
            let mut data = [0];
            assert_eq!(export.read(file, 512, &mut data), Ok(1));
            assert_eq!(data, [0x77]);
            export.release(file);
            drop(export);

            let fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            let file = export.walk(root, name).unwrap();
            assert_eq!(export.stat(file).st_nlink, expected);
            assert_eq!(export.qid(file).path, inode);
            assert_eq!(export.walk(root, b"added").is_ok(), operation == "link" && flushes >= 5);
            let existing = export.walk(root, b"existing");
            if operation == "unlink" && flushes >= 5 {
                assert_eq!(existing, Err(crate::ENOENT));
            } else if operation == "replace" && flushes >= 5 {
                let replacement = existing.unwrap();
                assert_ne!(replacement, file);
                assert_eq!(export.stat(replacement).st_size, 0);
            } else {
                assert_eq!(existing, Ok(file));
            }
        }
    }
}

#[test]
fn texfat_link_reuses_a_deleted_set_without_growing_the_directory() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, _) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(32),
    };
    let capacity = device.capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 8];
    let keeper = "keep".repeat(33);
    let request = |name, flags| Create {
        name,
        mode: 0o755,
        gid: 0,
        flags,
    };
    {
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let source = export.walk(root, "é".as_bytes()).unwrap();
        export.link(root, source, b"another").unwrap();
        let parent = export.create(root, request(b"destination", None)).unwrap();
        export.create(parent, request(b"hole", Some(crate::O_RDWR))).unwrap();
        export.create(parent, request(keeper.as_bytes(), Some(crate::O_RDWR))).unwrap();
        export.unlink(parent, b"hole", false).unwrap();
        assert_eq!(export.stat(parent).st_size, 1024);
        export.link(parent, source, b"linked").unwrap();
        assert_eq!(export.stat(parent).st_size, 1024);
        assert_eq!(export.walk(parent, b"linked"), Ok(source));
        assert_eq!(export.stat(source).st_nlink, 3);
        assert!(export.walk(parent, keeper.as_bytes()).is_ok());
    }
    let disk = Disk(sectors.borrow().0.clone());
    let mut fs = Filesystem::mount(disk, 0, capacity, &mut upcase).unwrap();
    let parent = fs.lookup(fs.root(), "destination").unwrap().stream;
    assert_eq!(parent.data_length, 1024);
    assert_eq!(fs.lookup(parent, "linked").unwrap().offset, 512);
    assert_eq!(fs.lookup(parent, &keeper).unwrap().offset, 640);
}

#[test]
fn texfat_hard_links_publish_the_backing_file_and_names_as_one_change() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};

    for flushes in [2, 3, 20] {
        let (mut disk, heap) = writable_texfat_sample();
        if flushes == 20 {
            let directory = &mut disk.0[heap + 7];
            directory[1] = 2;
            directory[96..160].fill(0);
            seal_primary_set(&mut directory[..96]);
        }
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 8];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let name = "é".as_bytes();
        let file = export.walk(root, name).unwrap();
        export.retain(file);
        let inode = export.stat(file).st_ino;
        assert_eq!(
            export.link(root, file, b"alias"),
            if flushes == 20 { Ok(()) } else { Err(EIO) }
        );
        assert_eq!(export.stat(file).st_ino, inode);
        assert_eq!(export.stat(file).st_nlink, if flushes == 2 { 1 } else { 2 });
        assert_eq!(export.walk(root, name), Ok(file));
        assert_eq!(
            export.walk(root, b"alias"),
            if flushes == 2 {
                Err(crate::ENOENT)
            } else {
                Ok(file)
            }
        );
        let mut data = [0];
        assert_eq!(export.read(file, 512, &mut data), Ok(1));
        assert_eq!(data, [0x77]);
        if flushes == 20 {
            export.link(root, file, b"third").unwrap();
            assert_eq!(export.stat(file).st_nlink, 3);
            export.rename((root, b"third"), (root, b"moved")).unwrap();
            assert_eq!(export.walk(root, b"moved"), Ok(file));
            let alias = export.walk(root, b"alias").unwrap();
            assert_eq!(export.write(alias, 512, b"A"), Ok(1));
            assert_eq!(export.read(file, 512, &mut data), Ok(1));
            assert_eq!(data, *b"A");
            for (alias, remaining) in [(name, 2), (b"alias", 1), (b"moved", 0)] {
                export.unlink(root, alias, false).unwrap();
                assert_eq!(export.stat(file).st_nlink, remaining);
            }
            assert_eq!(export.write(file, 512, b"z"), Ok(1));
            assert_eq!(export.read(file, 512, &mut data), Ok(1));
            assert_eq!(data, *b"z");
        }
        export.release(file);

        let disk = Disk(sectors.borrow().0.clone());
        let mut table = Box::new([0; 65536]);
        let fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
        let mut nodes = Box::new(ExfatNodes::new());
        let mut remount = ExfatExport::new(fs, &mut nodes);
        let root = remount.attach(b"root", 0, b"").unwrap();
        if flushes == 20 {
            assert_eq!(remount.walk(root, name), Err(crate::ENOENT));
            assert_eq!(remount.walk(root, b"alias"), Err(crate::ENOENT));
        } else {
            let file = remount.walk(root, name).unwrap();
            assert_eq!(
                remount.stat(file).st_nlink,
                if flushes == 2 { 1 } else { 2 }
            );
            assert_eq!(
                remount.walk(root, b"alias"),
                if flushes == 2 {
                    Err(crate::ENOENT)
                } else {
                    Ok(file)
                }
            );
        }
    }
}

#[test]
fn texfat_unlinks_or_replaces_a_first_cluster_alias_and_preserves_open_data() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    let (disk, heap) = writable_texfat_sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = |flushes| WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(flushes),
    };
    let capacity = device(0).capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = [0; 1024];
    let mut stack = [RepairCursor::new(); 8];
    let original = "é".as_bytes();
    {
        let fs = Filesystem::mount(device(24), 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, original).unwrap();
        export.link(root, file, b"alias").unwrap();
        let replacement = export
            .create(
                root,
                Create {
                    name: b"source",
                    mode: 0o644,
                    gid: 0,
                    flags: Some(2),
                },
            )
            .unwrap();
        assert_eq!(export.write(replacement, 0, b"R"), Ok(1));
    }
    {
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        let root = fs.root();
        let mut stable_offset = 96;
        for name in ["alias", "source"] {
            let entry = fs.lookup(root, name).unwrap();
            assert!(entry.offset >= 512);
            for offset in (entry.offset..entry.next_offset).step_by(32) {
                let mut record = [0; 32];
                assert_eq!(fs.volume.read(root, offset, &mut record), Ok(32));
                let cluster = fs.volume.cluster_at(root, (offset / 512) as u32).unwrap();
                let sector = fs.volume.cluster_lba(cluster) as usize;
                let mut disk = sectors.borrow_mut();
                disk.0[heap][stable_offset..stable_offset + 32].copy_from_slice(&record);
                disk.0[sector][offset as usize % 512] &= 0x7f;
                stable_offset += 32;
            }
        }
    }
    let before = sectors.borrow().0.clone();
    for (flushes, last, replace) in
        [0, 1, 2, 5].into_iter().flat_map(|flushes| {
            [false, true].into_iter().flat_map(move |last| {
                [false, true].into_iter().map(move |replace| (flushes, last, replace))
            })
        })
    {
        sectors.borrow_mut().0.clone_from(&before);
        let disk = device(flushes);
        if last {
            let fs = Filesystem::mount(device(8), 0, capacity, &mut upcase)
                .unwrap()
                .with_texfat_workspace(&mut claimed, &mut stack);
            let mut nodes = Box::new(ExfatNodes::new());
            let mut export = ExfatExport::new(fs, &mut nodes);
            let root = export.attach(b"root", 0, b"").unwrap();
            export.unlink(root, original, false).unwrap();
        }
        let fs = Filesystem::mount(disk, 0, capacity, &mut upcase)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, b"alias").unwrap();
        export.retain(file);
        let replacement = export.walk(root, b"source").unwrap();
        let result = if replace {
            export.rename((root, b"source"), (root, b"alias"))
        } else {
            export.unlink(root, b"alias", false)
        };
        assert_eq!(result, if flushes == 5 { Ok(()) } else { Err(EIO) });
        match (flushes, replace) {
            (0, _) => assert_eq!(export.walk(root, b"alias"), Ok(file)),
            (_, true) => assert_eq!(export.walk(root, b"alias"), Ok(replacement)),
            _ => assert_eq!(export.walk(root, b"alias"), Err(crate::ENOENT)),
        }
        assert_eq!(export.walk(root, b"source").is_ok(), !replace || flushes == 0);
        assert_eq!(
            export.stat(file).st_nlink,
            u32::from(!last) + u32::from(flushes == 0)
        );
        assert_eq!(export.walk(root, original).is_ok(), !last);
        let mut data = [0];
        assert_eq!(export.read(file, 512, &mut data), Ok(1));
        assert_eq!(data, [0x77]);
        export.release(file);
        drop(export);

        if flushes == 1 && !last {
            let volume = Volume::mount(device(8), 0, capacity).unwrap();
            assert_eq!(
                repair_links(
                    volume,
                    &mut upcase,
                    &mut claimed,
                    &mut stack,
                    &mut [RepairLink::default(); 8],
                ),
                Ok(1)
            );
        }
        let mut fs = Filesystem::mount(device(0), 0, capacity, &mut upcase).unwrap();
        assert_eq!(fs.cluster_allocated(5), Ok(!last || flushes != 5));
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        assert_eq!(export.walk(root, b"alias").is_ok(), replace || flushes == 0);
        let replacement = if replace && flushes != 0 {
            assert_eq!(export.walk(root, b"source"), Err(crate::ENOENT));
            export.walk(root, b"alias").unwrap()
        } else {
            export.walk(root, b"source").unwrap()
        };
        assert_eq!(export.read(replacement, 0, &mut data), Ok(1));
        assert_eq!(data, *b"R");
        if last {
            assert_eq!(export.walk(root, original), Err(crate::ENOENT));
        } else {
            let file = export.walk(root, original).unwrap();
            assert_eq!(export.stat(file).st_nlink, 1 + u32::from(flushes == 0));
        }
    }
}

#[test]
fn texfat_rename_replaces_a_hard_link_and_orphans_only_the_last_name() {
    use crate::ninep::{Create, ExfatExport, ExfatNodes, Tree};

    for flushes in [14, 15, 18] {
        let (disk, _) = writable_texfat_sample();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut table = Box::new([0; 65536]);
        let mut claimed = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 8];
        let fs = Filesystem::mount(device, 0, capacity, &mut table)
            .unwrap()
            .with_texfat_workspace(&mut claimed, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let original = "é".as_bytes();
        let old = export.walk(root, original).unwrap();
        export.retain(old);
        export.link(root, old, b"alias").unwrap();
        let snapshot = sectors.borrow().0.clone();
        export.rename((root, b"alias"), (root, original)).unwrap();
        assert_eq!(sectors.borrow().0, snapshot);

        for (name, content) in [(b"new".as_slice(), b"R"), (b"last", b"L")] {
            let replacement = export
                .create(
                    root,
                    Create {
                        name,
                        mode: 0o644,
                        gid: 0,
                        flags: Some(crate::O_RDWR),
                    },
                )
                .unwrap();
            assert_eq!(export.write(replacement, 0, content), Ok(1));
        }
        export.rename((root, b"new"), (root, b"alias")).unwrap();
        assert_eq!(export.stat(old).st_nlink, 1);
        assert_eq!(sectors.borrow().0[0][106] & 2, 0);
        assert_ne!(export.walk(root, b"alias"), Ok(old));
        assert_eq!(export.walk(root, original), Ok(old));
        let replacement = export.walk(root, b"last").unwrap();
        assert_eq!(
            export.rename((root, b"last"), (root, original)),
            if flushes == 18 { Ok(()) } else { Err(EIO) }
        );
        let published = flushes != 14;
        assert_eq!(export.stat(old).st_nlink, u32::from(!published));
        assert_eq!(
            export.walk(root, original),
            Ok(if published { replacement } else { old })
        );
        let mut byte = [0];
        assert_eq!(export.read(old, 512, &mut byte), Ok(1));
        assert_eq!(byte, [0x77]);
        export.release(old);

        let disk = Disk(sectors.borrow().0.clone());
        assert_eq!(disk.0[0][106] & 2, if flushes == 15 { 2 } else { 0 });
        let mut table = Box::new([0; 65536]);
        let mut fs = Filesystem::mount(disk, 0, capacity, &mut table).unwrap();
        assert_eq!(fs.cluster_allocated(5), Ok(flushes != 18));
        let entry = fs.lookup(fs.root(), "é").unwrap();
        if published {
            assert_eq!(fs.read(entry, 0, &mut byte), Ok(1));
            assert_eq!(byte, *b"L");
            assert_eq!(fs.lookup(fs.root(), "last"), Err(crate::ENOENT));
        } else {
            assert!(matches!(entry.links(), Links::Alias(_)));
            assert!(fs.lookup(fs.root(), "last").is_ok());
        }
    }
}

#[test]
fn refuses_to_change_the_bitmap_if_two_files_claim_the_same_clusters() {
    let (mut disk, heap) = sample();
    let root = &mut disk.0[heap];
    root.copy_within(64..160, 160);
    put16(
        root,
        160 + 36,
        sum16(u16::from(b'Z').to_le_bytes().into_iter()),
    );
    put16(root, 160 + 66, u16::from(b'Z'));
    let checksum = sum16(root[160..162].iter().chain(&root[164..256]).copied());
    put16(root, 162, checksum);
    disk.0[heap + 1][0] &= !1;
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(0),
    };
    let capacity = device.capacity();
    let volume = Volume::mount(device, 0, capacity).unwrap();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
    let mut stack = [RepairCursor::default(); 4];
    assert_eq!(
        repair_allocation_bitmap(volume, &mut upcase, &mut claimed, &mut stack),
        Err(EIO)
    );
    assert_eq!(sectors.borrow().0[0][106] & 2, 0);
    assert_eq!(sectors.borrow().0[heap + 1][0] & 1, 0);
}

#[test]
fn change_time_is_independent_of_access_and_modification_times() {
    use crate::ninep::{ExfatExport, ExfatNodes, SetAttributes, Tree};
    use crate::stat::{TimeUpdate, Timespec};
    use core::sync::atomic::{AtomicI64, Ordering::Relaxed};

    static SECONDS: AtomicI64 = AtomicI64::new(1_700_000_000);
    fn clock() -> Result<Timespec, u32> {
        Ok(Timespec::new(SECONDS.load(Relaxed), 123_456_789))
    }

    let (disk, _) = sample();
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(128),
    };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut nodes = ExfatNodes::new();
    let name = "é".as_bytes();
    let older = Timespec::new(955_555_500, 0);
    {
        let fs = Filesystem::mount(device(), 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(clock);
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let file = export.walk(root, name).unwrap();

        let original_ctime = export.stat(file).st_ctim;
        assert_eq!(export.write(file, u64::MAX, b"x"), Err(crate::EFBIG));
        assert_eq!(export.stat(file).st_ctim, original_ctime);
        let original_mtime = export.stat(file).st_mtim;
        export
            .setattr(
                file,
                SetAttributes {
                    mode: Some(0o640),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(export.stat(file).st_mtim, original_mtime);
        assert_eq!(export.stat(file).st_ctim, clock().unwrap());

        SECONDS.fetch_add(1, Relaxed);
        export
            .setattr(
                file,
                SetAttributes {
                    times: [TimeUpdate::Explicit(older); 2],
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(export.stat(file).st_mtim, older);
        assert_eq!(export.stat(file).st_ctim, clock().unwrap());

        let expected_ctime = clock().unwrap();
        SECONDS.fetch_add(2, Relaxed);
        assert_eq!(export.read(file, 0, &mut [0; 1]), Ok(1));
        assert!(export.stat(file).st_atim.tv_sec > older.tv_sec);
        assert_eq!(export.stat(file).st_ctim, expected_ctime);

        assert_eq!(export.write(file, 0, b"c"), Ok(1));
        assert_eq!(export.stat(file).st_ctim, clock().unwrap());
    }

    let fs = Filesystem::mount(device(), 0, capacity, &mut upcase).unwrap();
    let mut export = ExfatExport::new(fs, &mut nodes);
    let root = export.attach(b"root", 0, b"").unwrap();
    let file = export.walk(root, name).unwrap();
    assert_eq!(export.stat(file).st_ctim, clock().unwrap());
    assert_ne!(
        export.stat(file).st_mtim.tv_nsec,
        export.stat(file).st_ctim.tv_nsec
    );
}

#[test]
fn texfat_access_time_update_preserves_reads_when_it_cannot_commit() {
    use crate::ninep::{ExfatExport, ExfatNodes, Tree};
    use crate::stat::Timespec;

    fn clock() -> Result<Timespec, u32> {
        Ok(Timespec::new(1_700_000_000, 0))
    }

    for (flushes, full, offset) in [
        (0, false, 512),
        (1, false, 512),
        (2, false, 512),
        (2, true, 512),
        (0, false, 96),
        (1, false, 96),
        (3, false, 96),
        (3, true, 96),
        (0, false, 480),
        (1, false, 480),
        (3, true, 480),
    ] {
        let (mut disk, heap) = writable_texfat_sample();
        let stable = offset < 512;
        if stable {
            let entry_sector = disk.0[heap + 7];
            disk.0[heap + 7].fill(0);
            if offset == 480 {
                disk.0[heap][offset..].copy_from_slice(&entry_sector[..32]);
                disk.0[heap + 7][..128].copy_from_slice(&entry_sector[32..160]);
            } else {
                disk.0[heap][96..288].copy_from_slice(&entry_sector[..192]);
            }
        }
        if full {
            disk.0[heap + 1].fill(0xff);
        }
        let original = disk.0.clone();
        let sectors = Rc::new(RefCell::new(disk));
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let mut upcase = Box::new([0; 65536]);
        let mut workspace = vec![0; 1024];
        let mut stack = [RepairCursor::new(); 4];
        let fs = Filesystem::mount(device, 0, capacity, &mut upcase)
            .unwrap()
            .with_clock(clock)
            .with_texfat_workspace(&mut workspace, &mut stack);
        let mut nodes = Box::new(ExfatNodes::new());
        let mut export = ExfatExport::new(fs, &mut nodes);
        let root = export.attach(b"root", 0, b"").unwrap();
        let name = "é".as_bytes();
        let file = export.walk(root, name).unwrap();
        let before = export.stat(file);
        let published = flushes != 0 && (stable || !full);
        let expected_atime = if published {
            clock().unwrap()
        } else {
            before.st_atim
        };
        assert_ne!(before.st_atim, clock().unwrap());
        for _ in 0..2 {
            let mut data = [0];
            assert_eq!(export.read(file, 0, &mut data), Ok(1));
            assert_eq!(data, [0x55]);
            let after = export.stat(file);
            assert_eq!(after.st_atim, expected_atime);
            assert_eq!(after.st_mtim, before.st_mtim);
            assert_eq!(after.st_ctim, before.st_ctim);
        }
        let disk = Disk(sectors.borrow().0.clone());
        if stable {
            assert_eq!(disk.0[1..heap], original[1..heap]);
            assert_eq!(disk.0[heap + 1..], original[heap + 1..]);
        } else if full {
            assert_eq!(disk.0, original);
        }
        let mut remount_case = Box::new([0; 65536]);
        let mut remount = Filesystem::mount(disk, 0, capacity, &mut remount_case).unwrap();
        let entry = remount.lookup(remount.root(), "é").unwrap();
        assert_eq!(entry.times()[0], expected_atime);
        assert_eq!(entry.change_time(), before.st_ctim);
        assert_eq!(
            remount.geometry().active_fat,
            u8::from(published && !stable)
        );
    }
}

#[test]
fn repair_clean_requires_exact_ownership_and_preserves_bad_clusters() {
    for texfat in [false, true] {
        let sectors = Rc::new(RefCell::new(Disk(vec![[0; 512]; 2048])));
        let device = || WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(16),
        };
        let capacity = device().capacity();
        if texfat {
            format_texfat(&mut device(), 0, capacity, 1, "").unwrap();
        } else {
            format(&mut device(), 0, capacity, 1, "").unwrap();
        }
        {
            let mut disk = sectors.borrow_mut();
            let heap = le32_for_test(&disk.0[0], 88) as usize;
            let fat = le32_for_test(&disk.0[0], 80) as usize;
            put32(&mut disk.0[fat], 9 * 4, super::volume::BAD_CLUSTER);
            disk.0[0][106] |= 2;
            disk.0[heap][0] |= 1 << 7;
        }
        let clean = || {
            let mut upcase = Box::new([0; 65536]);
            let volume = Volume::mount(device(), 0, capacity).unwrap();
            repair_clean(
                volume,
                &mut upcase,
                &mut [0; 128],
                &mut [RepairCursor::new(); 4],
                &mut [],
            )
        };
        let original = sectors.borrow().0.clone();
        let heap = le32_for_test(&original[0], 88) as usize;
        for mask in [1, 1 << 7, 0] {
            sectors.borrow_mut().0[heap][0] ^= mask;
            // The first two cases are missing allocations. The last adds a lost cluster.
            if mask == 0 {
                sectors.borrow_mut().0[heap][1] |= 1;
            }
            let damaged = sectors.borrow().0.clone();
            assert_eq!(clean(), Err(EIO));
            assert_eq!(sectors.borrow().0, damaged);
            sectors.borrow_mut().0[heap] = original[heap];
        }
        assert_eq!(clean(), Ok(true));
        assert_eq!(clean(), Ok(false));
        let mut expected = original;
        expected[0][106] &= !2;
        assert_eq!(sectors.borrow().0, expected);
    }
}

#[test]
fn repairs_a_name_hash_and_fat_terminator_without_changing_file_data() {
    let (mut disk, heap) = sample();
    let original = disk.0.clone();
    disk.0[heap][64 + 36] ^= 1;
    put32(&mut disk.0[24], 7 * 4, 0);
    put32(&mut disk.0[24], 3 * 4, 0);
    put32(&mut disk.0[24], 4 * 4, 7);
    let sectors = Rc::new(RefCell::new(disk));
    let device = || WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(16),
    };
    let capacity = device().capacity();
    let mut upcase = Box::new([0; 65536]);
    let mut stack = [RepairCursor::default(); 4];
    let mut edits = [RepairEdit::default(); 5];

    let repair =
        |upcase: &mut UpcaseTable, stack: &mut [RepairCursor], edits: &mut [RepairEdit]| {
            let volume = Volume::mount(device(), 0, capacity).unwrap();
            let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
            repair_metadata(volume, upcase, &mut claimed, stack, edits)
        };
    assert_eq!(repair(&mut upcase, &mut stack, &mut edits), Ok(4));
    assert_eq!(sectors.borrow().0, original);
    assert_eq!(repair(&mut upcase, &mut stack, &mut edits), Ok(0));
    {
        let mut disk = sectors.borrow_mut();
        let set = &mut disk.0[heap][64..160];
        set[36] ^= 1;
        let checksum = sum16(set[..2].iter().chain(&set[4..]).copied());
        put16(set, 2, checksum);
    }
    assert_eq!(repair(&mut upcase, &mut stack, &mut edits), Ok(1));
    assert_eq!(sectors.borrow().0, original);
}

#[test]
fn metadata_repair_leaves_a_planned_fix_unwritten_if_another_set_is_ambiguous() {
    let (mut disk, heap) = sample();
    put32(&mut disk.0[24], 7 * 4, 0);
    let root = &mut disk.0[heap];
    root.copy_within(64..160, 160);
    root[162] ^= 1;
    let original = disk.0.clone();
    let sectors = Rc::new(RefCell::new(disk));
    let device = WritableDisk {
        sectors: sectors.clone(),
        flushes_left: Cell::new(0),
    };
    let capacity = device.capacity();
    let volume = Volume::mount(device, 0, capacity).unwrap();
    let mut upcase = Box::new([0; 65536]);
    let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
    let mut stack = [RepairCursor::default(); 4];
    let mut edits = [RepairEdit::default(); 4];

    assert_eq!(
        repair_metadata(volume, &mut upcase, &mut claimed, &mut stack, &mut edits),
        Err(EIO)
    );
    assert_eq!(sectors.borrow().0, original);
}

#[test]
fn interrupted_name_hash_repair_can_be_retried() {
    let (mut disk, heap) = sample();
    let original = disk.0[heap];
    let set = &mut disk.0[heap][64..160];
    set[36] ^= 1;
    let checksum = sum16(set[..2].iter().chain(&set[4..]).copied());
    put16(set, 2, checksum);
    let sectors = Rc::new(RefCell::new(disk));
    let repair = |flushes| {
        let device = WritableDisk {
            sectors: sectors.clone(),
            flushes_left: Cell::new(flushes),
        };
        let capacity = device.capacity();
        let volume = Volume::mount(device, 0, capacity).unwrap();
        let mut upcase = Box::new([0; 65536]);
        let mut claimed = vec![0; volume.geometry().cluster_count.div_ceil(8) as usize];
        let mut stack = [RepairCursor::default(); 4];
        repair_metadata(
            volume,
            &mut upcase,
            &mut claimed,
            &mut stack,
            &mut [RepairEdit::default(); 1],
        )
    };
    assert_eq!(repair(1), Err(EIO));
    assert_ne!(sectors.borrow().0[0][106] & 2, 0);
    assert_eq!(repair(16), Ok(1));
    assert_eq!(sectors.borrow().0[heap], original);
    assert_ne!(sectors.borrow().0[0][106] & 2, 0);
}

#[test]
fn link_count_respects_the_guest_pathconf_limit() {
    use super::{next_link_count, Links, LINK_MAX};
    assert_eq!(next_link_count(Links::None), Ok(2));
    assert_eq!(next_link_count(Links::Backing(LINK_MAX - 1)), Ok(LINK_MAX));
    assert_eq!(next_link_count(Links::Backing(LINK_MAX)), Err(crate::EMLINK));
    assert_eq!(next_link_count(Links::Backing(u32::MAX)), Err(crate::EMLINK));
}
