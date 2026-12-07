use crate::{exfat_limits::ACCESS_SECONDS_PER_TICK, stat::Timespec, EINVAL};

use super::volume::le32;

const SECONDS_PER_DAY: i64 = 86_400;
const MIN_DATE: i64 = 315_532_800; // 1980-01-01, first representable date.
const MAX_DATE: i64 = 4_354_819_199; // 2107-12-31 23:59:59.
const DAYS_IN_MONTH: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

pub(crate) const TIMESTAMP_BYTES: usize = 17;

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Created = 0,
    Modified = 1,
    Accessed = 2,
}

pub(crate) fn decode(fields: &[u8; TIMESTAMP_BYTES], kind: Kind) -> Timespec {
    let index = kind as usize;
    let value = le32(fields, index * 4);
    let year = 1980 + (value >> 25) as u16;
    let month = (value >> 21) as u8 & 15;
    let day = (value >> 16) as u8 & 31;
    let hour = (value >> 11) as u8 & 31;
    let minute = (value >> 5) as u8 & 63;
    let second = (value & 31) as u8 * ACCESS_SECONDS_PER_TICK;
    let ticks = if index == 2 { 0 } else { fields[12 + index] };
    if !(1..=12).contains(&month)
        || day == 0
        || day > month_length(year, month)
        || hour > 23
        || minute > 59
        || second > 58
        || ticks > 199
    {
        return Timespec::default();
    }
    let zone = fields[14 + index];
    // The seven low bits hold a signed number of quarter-hours.
    let offset = if zone & 0x80 == 0 {
        0
    } else {
        ((zone << 1) as i8) >> 1
    };
    let days = (1980..year).map(year_length).sum::<i64>()
        + (1..month)
            .map(|month| i64::from(month_length(year, month)))
            .sum::<i64>()
        + i64::from(day - 1);
    let seconds = MIN_DATE
        + days * SECONDS_PER_DAY
        + i64::from(hour) * 3600
        + i64::from(minute) * 60
        + i64::from(second)
        + i64::from(ticks / 100)
        - i64::from(offset) * 900;
    Timespec::new(seconds, i32::from(ticks % 100) * 10_000_000)
}

pub(crate) fn validate(time: Timespec) -> Result<(), u32> {
    if !(MIN_DATE..=MAX_DATE).contains(&time.tv_sec) || !(0..1_000_000_000).contains(&time.tv_nsec)
    {
        return Err(EINVAL);
    }
    Ok(())
}

pub(crate) fn encode(
    fields: &mut [u8; TIMESTAMP_BYTES],
    kind: Kind,
    time: Timespec,
) -> Result<(), u32> {
    validate(time)?;
    let local = time.tv_sec - MIN_DATE;
    let mut days = local / SECONDS_PER_DAY;
    let seconds = (local % SECONDS_PER_DAY) as u32;
    let mut year = 1980;
    while days >= year_length(year) {
        days -= year_length(year);
        year += 1;
    }
    let mut month = 1;
    while days >= i64::from(month_length(year, month)) {
        days -= i64::from(month_length(year, month));
        month += 1;
    }
    let day = days as u32 + 1;
    let index = kind as usize;
    let value = (u32::from(year - 1980) << 25)
        | (u32::from(month) << 21)
        | (day << 16)
        | ((seconds / 3600) << 11)
        | (((seconds / 60) % 60) << 5)
        | ((seconds % 60) / u32::from(ACCESS_SECONDS_PER_TICK));
    fields[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    if index != 2 {
        fields[12 + index] = (seconds % 2) as u8 * 100 + (time.tv_nsec / 10_000_000) as u8;
    }
    fields[14 + index] = 0x80; // UTC, with a valid offset.
    Ok(())
}

pub(crate) fn clock_time(time: Timespec) -> Timespec {
    Timespec::new(time.tv_sec.clamp(MIN_DATE, MAX_DATE), time.tv_nsec)
}

fn leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn year_length(year: u16) -> i64 {
    365 + i64::from(leap(year))
}

fn month_length(year: u16, month: u8) -> u8 {
    DAYS_IN_MONTH[usize::from(month - 1)] + u8::from(month == 2 && leap(year))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_offset_and_ten_millisecond_increment_follow_the_disk_format() {
        let mut fields = [0; TIMESTAMP_BYTES];
        let leap_day = Timespec::new(951_782_401, 987_654_321); // 2000-02-29 00:00:01 UTC
        encode(&mut fields, Kind::Modified, leap_day).unwrap();
        assert_eq!(
            decode(&fields, Kind::Modified),
            Timespec::new(leap_day.tv_sec, 980_000_000)
        );
        fields[15] = 0xfc; // UTC-01:00
        assert_eq!(
            decode(&fields, Kind::Modified),
            Timespec::new(leap_day.tv_sec + 3600, 980_000_000)
        );
        encode(&mut fields, Kind::Accessed, leap_day).unwrap();
        assert_eq!(
            decode(&fields, Kind::Accessed),
            Timespec::new(leap_day.tv_sec - 1, 0)
        );
        encode(&mut fields, Kind::Created, Timespec::new(MAX_DATE, 0)).unwrap();
        assert_eq!(decode(&fields, Kind::Created), Timespec::new(MAX_DATE, 0));
    }
}
