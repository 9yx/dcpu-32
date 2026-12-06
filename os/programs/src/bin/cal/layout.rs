//! Month grids for the civil calendar specified by XSI for cal.
use dcpu32_user::{
    calendar::{TimeLocale, days_from_civil, month_length},
    ffi::{unicode_columns, wcwidth},
};

const WIDTH: usize = 20;
const GUTTER: usize = 2;
const YEAR_WIDTH: usize = 3 * WIDTH + 2 * GUTTER;
const SPACES: &[u8; YEAR_WIDTH] = &[b' '; YEAR_WIDTH];
const TRANSITION_YEAR: i64 = 1752;

type Output<R> = core::result::Result<(), R>;

pub(super) fn month<R>(
    year: i64, month: i64, digits: &[u8], locale: &TimeLocale, mut write: impl FnMut(&[u8]) -> Output<R>,
) -> Output<R> {
    let (name, width) = fit(locale, locale.standalone_months[(month - 1) as usize].to_bytes(),
                            WIDTH - digits.len() - 1);
    write(&SPACES[..(WIDTH - width - digits.len() - 1) / 2])?;
    write(name)?;
    write(b" ")?;
    write(digits)?;
    write(b"\n")?;
    weekdays(locale, 1, &mut write)?;
    weeks(&[Grid::new(year, month)], &mut write)
}

pub(super) fn year<R>(
    year: i64, digits: &[u8], locale: &TimeLocale, mut write: impl FnMut(&[u8]) -> Output<R>,
) -> Output<R> {
    write(&SPACES[..(YEAR_WIDTH - digits.len()) / 2])?;
    write(digits)?;
    write(b"\n")?;
    for (quarter, months) in locale.standalone_months.chunks_exact(3).enumerate() {
        write(b"\n")?;
        for (index, month) in months.iter().enumerate() {
            let (name, width) = fit(locale, month.to_bytes(), WIDTH);
            let left = (WIDTH - width) / 2;
            write(&SPACES[..left])?;
            write(name)?;
            if index < 2 { write(&SPACES[..WIDTH + GUTTER - width - left])?; }
        }
        write(b"\n")?;
        weekdays(locale, 3, &mut write)?;
        let first = quarter as i64 * 3 + 1;
        let grids = [Grid::new(year, first), Grid::new(year, first + 1), Grid::new(year, first + 2)];
        weeks(&grids, &mut write)?;
    }
    Ok(())
}

struct Grid {
    days: [u8; 42],
    weeks: usize,
}

impl Grid {
    fn new(year: i64, month: i64) -> Self {
        let julian = (year, month) <= (TRANSITION_YEAR, 9);
        let first = if julian {
            let last = julian_ordinal(TRANSITION_YEAR, 9, 2);
            let next = days_from_civil(TRANSITION_YEAR, 9, 14);
            next - 1 + julian_ordinal(year, month, 1) - last
        } else {
            days_from_civil(year, month, 1)
        };
        let mut slot = (first + 4).rem_euclid(7) as usize;
        let last = if julian && month == 2 && year % 4 == 0 { 29 } else { month_length(year, month) };
        let mut days = [0; 42];
        for day in 1..=last {
            if (year, month) == (TRANSITION_YEAR, 9) && (3..=13).contains(&day) {
                continue;
            }
            days[slot] = day as u8;
            slot += 1;
        }
        Self { days, weeks: slot.div_ceil(7) }
    }
}

fn julian_ordinal(year: i64, month: i64, day: i64) -> i64 {
    // Restore the century leap days removed by the Gregorian formula.
    let prior = year - i64::from(month <= 2);
    days_from_civil(year, month, day) + prior / 100 - prior / 400
}

fn fit<'a>(locale: &TimeLocale, text: &'a [u8], limit: usize) -> (&'a [u8], usize) {
    let mut end = 0;
    let mut columns = 0;
    while let Some((ch, bytes)) = locale.decode(&text[end..]) {
        if ch.is_control() { break; }
        let Some(width) = usize::try_from(wcwidth(ch as i32)).ok().or_else(|| unicode_columns(ch)) else { break; };
        if columns + width > limit { break; }
        columns += width;
        end += bytes;
    }
    (&text[..end], columns)
}

fn weekdays<R>(locale: &TimeLocale, months: usize, write: &mut impl FnMut(&[u8]) -> Output<R>) -> Output<R> {
    let labels = locale.short_weekdays.map(|day| fit(locale, day.to_bytes(), 2));
    for month in 0..months {
        if month != 0 { write(&SPACES[..GUTTER])?; }
        for (index, (name, columns)) in labels.iter().enumerate() {
            write(&SPACES[..2 - columns + usize::from(index != 0)])?;
            write(name)?;
        }
    }
    write(b"\n")
}

fn weeks<R>(grids: &[Grid], write: &mut impl FnMut(&[u8]) -> Output<R>) -> Output<R> {
    let count = grids.iter().map(|grid| grid.weeks).max().unwrap_or(0);
    for week in 0..count {
        let mut output = [b' '; YEAR_WIDTH];
        for (grid, column) in grids.iter().zip(output.chunks_mut(WIDTH + GUTTER)) {
            for (day, slot) in grid.days[week * 7..][..7].iter().zip(column.chunks_mut(3)) {
                if *day != 0 {
                    slot[0] = if *day < 10 { b' ' } else { b'0' + day / 10 };
                    slot[1] = b'0' + day % 10;
                }
            }
        }
        line(&output, write)?;
    }
    Ok(())
}

fn line<R>(line: &[u8], write: &mut impl FnMut(&[u8]) -> Output<R>) -> Output<R> {
    let end = line.iter().rposition(|&byte| byte != b' ').map_or(0, |index| index + 1);
    write(&line[..end])?;
    write(b"\n")
}
