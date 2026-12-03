//! Month grids for the civil calendar specified by XSI for cal.
use dcpu32_user::calendar::{MONTHS, days_from_civil, month_length};

const WIDTH: usize = 20;
const GUTTER: usize = 2;
const YEAR_WIDTH: usize = 3 * WIDTH + 2 * GUTTER;
const WEEKDAYS: &[u8] = b"Su Mo Tu We Th Fr Sa";
const TRANSITION_YEAR: i64 = 1752;

type Output<R> = core::result::Result<(), R>;

pub(super) fn month<R>(
    year: i64, month: i64, digits: &[u8], mut write: impl FnMut(&[u8]) -> Output<R>,
) -> Output<R> {
    let name = MONTHS[(month - 1) as usize].to_bytes();
    let mut title = [b' '; WIDTH];
    let start = (WIDTH - name.len() - 1 - digits.len()) / 2;
    title[start..start + name.len()].copy_from_slice(name);
    let date = start + name.len() + 1;
    title[date..date + digits.len()].copy_from_slice(digits);
    line(&title, &mut write)?;
    line(WEEKDAYS, &mut write)?;
    weeks(&[Grid::new(year, month)], &mut write)
}

pub(super) fn year<R>(
    year: i64, digits: &[u8], mut write: impl FnMut(&[u8]) -> Output<R>,
) -> Output<R> {
    let mut title = [b' '; YEAR_WIDTH];
    center(&mut title, digits);
    line(&title, &mut write)?;
    for first in [1, 4, 7, 10] {
        write(b"\n")?;
        let mut labels = [b' '; YEAR_WIDTH];
        for (index, column) in labels.chunks_mut(WIDTH + GUTTER).enumerate() {
            center(&mut column[..WIDTH], MONTHS[first - 1 + index].to_bytes());
        }
        line(&labels, &mut write)?;
        for column in labels.chunks_mut(WIDTH + GUTTER) {
            column[..WIDTH].copy_from_slice(WEEKDAYS);
        }
        line(&labels, &mut write)?;
        let first = first as i64;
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

fn center(field: &mut [u8], text: &[u8]) {
    let start = (field.len() - text.len()) / 2;
    field[start..start + text.len()].copy_from_slice(text);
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
