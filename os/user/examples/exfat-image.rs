//! Create and repair offline exFAT volume images.

use dcpu32_user::{
    block::{
        partition::{repair_gpt as repair_partition_table, GptRepair, SinglePartition, TableKind},
        BlockDevice,
    },
    exfat, EIO, ENOMEM,
};
use std::{
    collections::hash_map::RandomState,
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    hash::BuildHasher,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

struct Image {
    file: File,
    blocks: u64,
    writable: bool,
}

impl BlockDevice for Image {
    fn capacity(&self) -> u64 {
        self.blocks
    }

    fn read_sector(&mut self, lba: u64, block: &mut [u8; 512]) -> Result<(), u32> {
        self.seek(lba)?;
        self.file.read_exact(block).map_err(|_| EIO)
    }

    fn read_only(&self) -> bool {
        !self.writable
    }

    fn write_sector(&mut self, lba: u64, block: &[u8; 512]) -> Result<(), u32> {
        self.seek(lba)?;
        self.file.write_all(block).map_err(|_| EIO)
    }

    fn flush(&mut self) -> Result<(), u32> {
        self.file.sync_all().map_err(|_| EIO)
    }
}

impl Image {
    fn seek(&mut self, lba: u64) -> Result<(), u32> {
        if lba >= self.blocks {
            return Err(EIO);
        }
        self.file
            .seek(SeekFrom::Start(lba * 512))
            .map_err(|_| EIO)?;
        Ok(())
    }
}

const USAGE: &str =
    "usage: exfat-image {new|new-texfat} IMAGE SIZE_MIB [LABEL] [--sector-size BYTES] [--cluster-size BYTES] [--partition-table mbr|gpt] | label IMAGE [LABEL] | repair-label IMAGE LABEL | repair-gpt IMAGE [--use-primary] | {repair-boot|repair-bitmap|repair-metadata|repair-links|repair-clean} IMAGE | {recover-orphans|recover-links} IMAGE DIRECTORY";

fn create(
    path: &OsString,
    size: &OsString,
    options: &[OsString],
    texfat: bool,
) -> Result<(), String> {
    let blocks = size
        .to_str()
        .and_then(|value| value.parse::<u64>().ok())
        .and_then(|mib| mib.checked_mul(2048))
        .filter(|&blocks| blocks != 0)
        .ok_or("SIZE_MIB must be a positive size supported by the block device")?;
    let (label, flags) = match options {
        [label, flags @ ..]
            if !matches!(
                label.to_str(),
                Some("--sector-size" | "--cluster-size" | "--partition-table")
            ) =>
        {
            (label.to_str().ok_or("LABEL must be valid UTF-8")?, flags)
        }
        _ => ("", options),
    };
    let mut sector_size = None;
    let mut cluster_size = None;
    let mut table = None;
    for pair in flags.chunks(2) {
        let [flag, bytes] = pair else {
            return Err(USAGE.to_owned());
        };
        let slot = match flag.to_str() {
            Some("--sector-size") if sector_size.is_none() => &mut sector_size,
            Some("--cluster-size") if cluster_size.is_none() => &mut cluster_size,
            Some("--partition-table") if table.is_none() => {
                table = Some(match bytes.to_str() {
                    Some("mbr") => TableKind::Mbr,
                    Some("gpt") => TableKind::Gpt,
                    _ => return Err("partition table must be mbr or gpt".into()),
                });
                continue;
            }
            _ => return Err(USAGE.to_owned()),
        };
        *slot = Some(
            bytes
                .to_str()
                .and_then(|value| value.parse::<u32>().ok())
                .ok_or("geometry sizes must be in bytes")?,
        );
    }
    let sector_size = sector_size.unwrap_or(512);
    if !matches!(sector_size, 512 | 1024 | 2048 | 4096) {
        return Err("sector size must be 512, 1024, 2048 or 4096 bytes".into());
    }
    if cluster_size.is_some_and(|size| {
        !size.is_power_of_two() || !(sector_size..=32 * 1024 * 1024).contains(&size)
    }) {
        return Err(
            "cluster size must be a power of two between the sector size and 32 MiB".into(),
        );
    }
    let serial = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u32;
    let error = |code| format!("format: {}", io::Error::from_raw_os_error(code as i32));
    let partition = table
        .map(|kind| SinglePartition::new(kind, blocks, sector_size))
        .transpose()
        .map_err(error)?;
    let start = partition.as_ref().map_or(0, SinglePartition::start);
    let image_blocks = partition
        .as_ref()
        .map_or(blocks, SinglePartition::image_blocks);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.try_lock().map_err(|error| error.to_string())?;
    file.set_len(image_blocks.checked_mul(512).ok_or("IMAGE size exceeds the host range")?)
        .map_err(|error| error.to_string())?;
    let mut image = Image {
        file,
        blocks: image_blocks,
        writable: true,
    };
    exfat::format_with_options(
        &mut image,
        start,
        blocks,
        serial,
        label,
        exfat::FormatOptions {
            sector_size,
            cluster_size,
            texfat,
        },
    )
    .map_err(error)?;
    if let Some(partition) = partition {
        let random = RandomState::new();
        partition
            .write(&mut image, guid(&random, 0), guid(&random, 1))
            .map_err(error)?;
    }
    Ok(())
}

fn guid(random: &RandomState, tag: u8) -> [u8; 16] {
    let mut result = [0; 16];
    result[..8].copy_from_slice(&random.hash_one((tag, 0u8)).to_le_bytes());
    result[8..].copy_from_slice(&random.hash_one((tag, 1u8)).to_le_bytes());
    result[7] = (result[7] & 0x0f) | 0x40;
    result[8] = (result[8] & 0x3f) | 0x80;
    result
}

fn open_offline(path: &OsString, writable: bool) -> Result<Image, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(writable)
        .open(path)
        .map_err(|error| error.to_string())?;
    if writable {
        file.try_lock()
    } else {
        file.try_lock_shared()
    }
    .map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    let size = metadata.len();
    if !metadata.is_file() || size % 512 != 0 {
        return Err("IMAGE must be a regular file with whole sectors".into());
    }
    let blocks = size / 512;
    Ok(Image {
        file,
        blocks,
        writable,
    })
}

fn repair_boot(path: &OsString) -> Result<(), String> {
    let mut image = open_offline(path, true)?;
    match exfat::repair_disk_boot(&mut image) {
        Ok(exfat::BootRepair::Primary) => {
            println!("Restored primary boot region. Volume remains dirty.")
        }
        Ok(exfat::BootRepair::Backup) => println!("Restored backup boot region."),
        Ok(exfat::BootRepair::None) => println!("Both boot regions are already valid."),
        Err(error) => {
            return Err(format!(
                "repair-boot: {}",
                std::io::Error::from_raw_os_error(error as i32)
            ))
        }
    }
    Ok(())
}

fn label(path: &OsString, update: Option<&OsString>) -> Result<(), String> {
    let image = open_offline(path, update.is_some())?;
    let error = |code| format!("label: {}", io::Error::from_raw_os_error(code as i32));
    let mut upcase = Box::new([0; 65536]);
    let mut fs = exfat::Filesystem::mount_disk(image, &mut upcase).map_err(error)?;
    if let Some(update) = update {
        fs.set_volume_label(update.to_str().ok_or("LABEL must be valid UTF-8")?)
            .map_err(error)?;
    } else {
        let units = fs.volume_label().map_err(error)?;
        let count = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        let label = String::from_utf16(&units[..count]).map_err(|error| error.to_string())?;
        println!("{label}");
    }
    Ok(())
}

fn repair_label(path: &OsString, name: &OsString) -> Result<(), String> {
    let name = name.to_str().ok_or("LABEL must be valid UTF-8")?;
    let error = |code| {
        format!(
            "repair-label: {}",
            io::Error::from_raw_os_error(code as i32)
        )
    };
    let volume = exfat::Volume::mount_disk_for_repair(open_offline(path, true)?).map_err(error)?;
    let mut upcase = Box::new([0; 65536]);
    exfat::repair_label(volume, &mut upcase, name).map_err(error)?;
    Ok(())
}

fn repair_gpt(path: &OsString, use_primary: bool) -> Result<(), String> {
    let mut image = open_offline(path, true)?;
    let result = repair_partition_table(&mut image, use_primary)
        .map_err(|error| format!("repair-gpt: {}", io::Error::from_raw_os_error(error as i32)))?;
    match result {
        GptRepair::Primary => println!("Restored the primary GPT from the backup."),
        GptRepair::Backup => println!("Restored the backup GPT from the primary."),
        GptRepair::None => println!("Both GPT copies are already valid and agree."),
        GptRepair::Conflict => {
            return Err("repair-gpt: both GPT copies are valid but disagree; use --use-primary to keep the primary layout".into());
        }
    }
    Ok(())
}

fn repair(path: &OsString, operation: &str) -> Result<(), String> {
    let image = open_offline(path, true)?;
    let error = |code: u32| {
        format!(
            "{operation}: {}",
            std::io::Error::from_raw_os_error(code as i32),
        )
    };
    let volume = exfat::Volume::mount_disk_for_repair(image).map_err(error)?;
    let mut claimed = allocation_scratch(volume.geometry())?;
    let mut upcase = Box::new([0; 65536]);
    let mut stack = vec![exfat::RepairCursor::default(); 1024];
    if operation == "repair-links" {
        let mut links = vec![exfat::RepairLink::default(); 65_536];
        let repaired =
            exfat::repair_links(volume, &mut upcase, &mut claimed, &mut stack, &mut links)
                .map_err(error)?;
        println!("Repaired hard link counts: {repaired}");
    } else if operation == "repair-clean" {
        let mut links = vec![exfat::RepairLink::default(); 65_536];
        let changed =
            exfat::repair_clean(volume, &mut upcase, &mut claimed, &mut stack, &mut links)
                .map_err(error)?;
        println!(
            "{}",
            if changed {
                "Cleared the volume dirty flag."
            } else {
                "Volume is already clean."
            }
        );
    } else if operation == "repair-metadata" {
        let mut edits = vec![exfat::RepairEdit::default(); 4096];
        let repaired =
            exfat::repair_metadata(volume, &mut upcase, &mut claimed, &mut stack, &mut edits)
                .map_err(error)?;
        println!("Repaired FAT tails and name hashes: {repaired}");
    } else {
        let restored =
            exfat::repair_allocation_bitmap(volume, &mut upcase, &mut claimed, &mut stack)
                .map_err(error)?;
        println!("Restored allocated cluster bits: {restored}");
    }
    Ok(())
}

fn allocation_scratch(geometry: exfat::Geometry) -> Result<Vec<u8>, String> {
    let bytes = geometry.cluster_count.div_ceil(8) as usize * usize::from(geometry.fat_count);
    let mut claimed = Vec::new();
    claimed
        .try_reserve_exact(bytes)
        .map_err(|error| error.to_string())?;
    claimed.resize(bytes, 0);
    Ok(claimed)
}

fn recover_orphans(path: &OsString, directory: &Path) -> Result<(), String> {
    let mut image = open_offline(path, false)?;
    let error = |code| {
        format!(
            "recover-orphans: {}",
            io::Error::from_raw_os_error(code as i32)
        )
    };
    let volume = exfat::Volume::mount_disk_for_inspection(&mut image).map_err(error)?;
    let mut claimed = allocation_scratch(volume.geometry())?;
    let mut upcase = Box::new([0; 65536]);
    let mut stack = vec![exfat::RepairCursor::default(); 1024];
    let mut extents = Vec::new();
    exfat::find_orphan_extents(volume, &mut upcase, &mut claimed, &mut stack, |extent| {
        extents.try_reserve(1).map_err(|_| ENOMEM)?;
        extents.push(extent);
        Ok(())
    })
    .map_err(error)?;
    if extents.is_empty() {
        println!("No unowned allocations found.");
        return Ok(());
    }

    fs::create_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for extent in extents {
        let last = extent.first_cluster + extent.cluster_count - 1;
        let name = format!("clusters-{:08X}-{last:08X}.bin", extent.first_cluster);
        save_recovered(directory, &name, |output| {
            let length = u64::from(extent.blocks) * 512;
            image
                .file
                .seek(SeekFrom::Start(u64::from(extent.start_lba) * 512))?;
            if io::copy(&mut (&mut image.file).take(length), output)? != length {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn recover_links(path: &OsString, directory: &Path) -> Result<(), String> {
    let image = open_offline(path, false)?;
    let error = |code| format!("recover-links: {}", io::Error::from_raw_os_error(code as i32));
    let volume = exfat::Volume::mount_disk_for_inspection(image).map_err(error)?;
    let mut claimed = allocation_scratch(volume.geometry())?;
    let mut upcase = Box::new([0; 65536]);
    let mut stack = vec![exfat::RepairCursor::default(); 1024];
    let mut links = vec![exfat::RepairLink::default(); 65_536];
    let mut files = Vec::new();
    let mut reader = exfat::find_unlinked_backings(
        volume,
        &mut upcase,
        &mut claimed,
        &mut stack,
        &mut links,
        |inode, entry| {
            files.try_reserve(1).map_err(|_| ENOMEM)?;
            files.push((inode, entry));
            Ok(())
        },
    )
    .map_err(error)?;
    if files.is_empty() {
        println!("No backing files without names found.");
        return Ok(());
    }

    fs::create_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let mut buffer = [0; 8192];
    for (inode, entry) in files {
        let name = format!("inode-{inode:016X}.bin");
        save_recovered(directory, &name, |output| {
            let mut offset = 0;
            while offset < entry.stream.data_length {
                let length = reader
                    .read(entry, offset, &mut buffer)
                    .map_err(|code| io::Error::from_raw_os_error(code as i32))?;
                if length == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                output.write_all(&buffer[..length])?;
                offset += length as u64;
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn save_recovered(
    directory: &Path,
    name: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), String> {
    let path = directory.join(name);
    let partial = path.with_extension("partial");
    let copied = (|| -> io::Result<()> {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        write(&mut output)?;
        output.sync_all()?;
        fs::rename(&partial, &path)
    })();
    copied.map_err(|error| format!("{}: {error}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command, path, size, rest @ ..] if command == "new" || command == "new-texfat" => {
            create(path, size, rest, command == "new-texfat")
        }
        [command, path] if command == "repair-boot" => repair_boot(path),
        [command, path] if command == "label" => label(path, None),
        [command, path, name] if command == "label" => label(path, Some(name)),
        [command, path, name] if command == "repair-label" => repair_label(path, name),
        [command, path] if command == "repair-gpt" => repair_gpt(path, false),
        [command, path, option] if command == "repair-gpt" && option == "--use-primary" => {
            repair_gpt(path, true)
        }
        [command, path, directory] if command == "recover-orphans" => {
            recover_orphans(path, Path::new(directory))
        }
        [command, path, directory] if command == "recover-links" => {
            recover_links(path, Path::new(directory))
        }
        [command, path]
            if matches!(
                command.to_str(),
                Some("repair-bitmap" | "repair-metadata" | "repair-links" | "repair-clean")
            ) =>
        {
            repair(path, command.to_str().unwrap())
        }
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("exfat-image: {error}");
            ExitCode::FAILURE
        }
    }
}
