//! Recover GPT metadata on an offline device.

use super::{crc32, le32, protective_size, BlockDevice, Gpt, BLOCK, EINVAL, ENODEV, EROFS};

/// Restore only primary GPT metadata. The caller grants exclusive access.
pub fn restore_primary_gpt<D: BlockDevice>(device: &mut D) -> Result<bool, u32> {
    let units = logical_units(device)?;
    match Gpt::verified(device, units, false) {
        Ok(primary) => {
            check_disjoint(device, &primary)?;
            Ok(false)
        }
        Err(EINVAL | ENODEV) => {
            let backup = Gpt::verified(device, units, true)?;
            check_disjoint(device, &backup)?;
            write_other(device, &backup)?;
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GptRepair {
    Primary,
    Backup,
    None,
    Conflict,
}

/// Recover either invalid copy. Require a decision when valid copies disagree.
pub fn repair_gpt<D: BlockDevice>(device: &mut D, use_primary: bool) -> Result<GptRepair, u32> {
    let units = logical_units(device)?;
    let primary = match Gpt::verified(device, units, false) {
        Ok(primary) => primary,
        Err(error) if use_primary => return Err(error),
        Err(EINVAL | ENODEV) => {
            let backup = Gpt::verified(device, units, true)?;
            check_disjoint(device, &backup)?;
            write_other(device, &backup)?;
            return Ok(GptRepair::Primary);
        }
        Err(error) => return Err(error),
    };
    check_disjoint(device, &primary)?;
    match Gpt::verified(device, units, true) {
        Ok(backup) => {
            if copies_agree(device, &primary, &backup)? {
                return Ok(GptRepair::None);
            }
            if !use_primary {
                return Ok(GptRepair::Conflict);
            }
        }
        Err(EINVAL | ENODEV) => {}
        Err(error) => return Err(error),
    }
    write_other(device, &primary)?;
    Ok(GptRepair::Backup)
}

fn logical_units<D: BlockDevice>(device: &mut D) -> Result<u64, u32> {
    if device.read_only() {
        return Err(EROFS);
    }
    if device.capacity() < 2 {
        return Err(ENODEV);
    }
    let mut sector = [0; 512];
    device.read_sector(0, &mut sector)?;
    if sector[510..] != [0x55, 0xaa] {
        return Err(ENODEV);
    }
    let protected = u64::from(protective_size(&sector[446..510])?.ok_or(ENODEV)?);
    let capacity = device.capacity();
    // Above the MBR limit its size saturates. Require a verified GPT
    // header and table to identify a unique logical sector size.
    let mut found = None;
    for units in [1, 2, 4, 8] {
        if (capacity / units)
            .saturating_sub(1)
            .min(u64::from(u32::MAX))
            != protected
            || capacity % units != 0
        {
            continue;
        }
        if protected != u64::from(u32::MAX) {
            return Ok(units);
        }
        if Gpt::verified(device, units, false).is_ok() || Gpt::verified(device, units, true).is_ok()
        {
            if found.replace(units).is_some() {
                return Err(EINVAL);
            }
        }
    }
    found.ok_or(EINVAL)
}

fn check_disjoint<D: BlockDevice>(device: &mut D, gpt: &Gpt) -> Result<(), u32> {
    gpt.visit(device, |device, index, _, partition| {
        gpt.visit(device, |_, other_index, _, other| {
            if other_index > index && partition.overlaps(other) {
                return Err(EINVAL);
            }
            Ok(())
        })
    })
}

fn copies_agree<D: BlockDevice>(device: &mut D, primary: &Gpt, backup: &Gpt) -> Result<bool, u32> {
    let first = read_header(device, primary)?;
    let second = read_header(device, backup)?;
    let size = le32(&first, 12) as usize;
    if first[..16] != second[..16]
        || first[20..24] != second[20..24]
        || first[40..72] != second[40..72]
        || first[80..size] != second[80..size]
    {
        return Ok(false);
    }
    let bytes = u64::from(primary.count) * u64::from(primary.entry_size);
    let mut first = [0; 512];
    let mut second = [0; 512];
    for offset in 0..bytes.div_ceil(BLOCK) {
        device.read_sector(primary.table + offset, &mut first)?;
        device.read_sector(backup.table + offset, &mut second)?;
        let len = (bytes - offset * BLOCK).min(BLOCK) as usize;
        if first[..len] != second[..len] {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read_header<D: BlockDevice>(device: &mut D, gpt: &Gpt) -> Result<[u8; 4096], u32> {
    let units = gpt.units;
    let last = device.capacity() / units - 1;
    let address = if gpt.backup { last } else { 1 } * units;
    let mut header = [0; 4096];
    let mut sector = [0; 512];
    for offset in 0..units {
        device.read_sector(address + offset, &mut sector)?;
        let begin = offset as usize * 512;
        header[begin..begin + 512].copy_from_slice(&sector);
    }
    Ok(header)
}

fn write_other<D: BlockDevice>(device: &mut D, source: &Gpt) -> Result<(), u32> {
    let units = source.units;
    let last = device.capacity() / units - 1;
    let table_lbas =
        (u64::from(source.count) * u64::from(source.entry_size)).div_ceil(units * BLOCK);
    let (here, other, table) = if source.backup {
        (1u64, last, 2u64)
    } else {
        (last, 1u64, last - table_lbas)
    };
    let mut header = read_header(device, source)?;
    let size = le32(&header, 12) as usize;
    header[16..20].fill(0);
    header[24..32].copy_from_slice(&here.to_le_bytes());
    header[32..40].copy_from_slice(&other.to_le_bytes());
    header[72..80].copy_from_slice(&table.to_le_bytes());
    let crc = !crc32(!0, &header[..size]);
    header[16..20].copy_from_slice(&crc.to_le_bytes());

    let header_block = here * units;
    let table_block = table * units;
    device.write_sector(header_block, &[0; 512])?;
    device.flush()?;
    let mut sector = [0; 512];
    for offset in 0..table_lbas * units {
        device.read_sector(source.table + offset, &mut sector)?;
        device.write_sector(table_block + offset, &sector)?;
    }
    for offset in 1..units {
        let begin = offset as usize * 512;
        device.write_sector(
            header_block + offset,
            header[begin..begin + 512].try_into().unwrap(),
        )?;
    }
    device.flush()?;
    device.write_sector(header_block, header[..512].try_into().unwrap())?;
    device.flush()
}

/// Select an unambiguous writable GPT partition by its exact ASCII label.
/// Require identical valid tables and never fall back to a recovered copy.
pub fn named_gpt<D: BlockDevice>(
    device: &mut D,
    sector_size: u32,
    name: &str,
) -> Result<super::Partition, u32> {
    if !matches!(sector_size, 512 | 1024 | 2048 | 4096)
        || name.is_empty()
        || name.len() > 36
        || !name.is_ascii()
        || name.contains('\0')
    {
        return Err(EINVAL);
    }
    let units = u64::from(sector_size / 512);
    let primary = Gpt::read(device, units, false)?;
    let backup = Gpt::read(device, units, true)?;
    for table in [&primary, &backup] {
        if table.count > 256 || table.entry_size != 128 {
            return Err(EINVAL);
        }
        table.check_crc(device)?;
    }
    if !copies_agree(device, &primary, &backup)? {
        return Err(EINVAL);
    }
    check_disjoint(device, &primary)?;
    let mut label = [0; 72];
    for (dst, byte) in label.iter_mut().step_by(2).zip(name.bytes()) {
        *dst = byte;
    }
    let mut result = None;
    primary.visit(device, |_, _, entry, part| {
        if entry[56..128] == label {
            if result.is_some() || entry[16..32] == [0; 16] {
                return Err(EINVAL);
            }
            if entry[55] & 0x10 != 0 {
                return Err(EROFS);
            }
            result = Some(part);
        }
        Ok(())
    })?;
    result.ok_or(ENODEV)
}
