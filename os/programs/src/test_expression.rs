//! POSIX test expression evaluation, independent of process and descriptor IPC.
use core::cmp::Ordering::{self, Equal, Greater, Less};
use dcpu32_user::{
    stat::{Stat, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK, S_ISGID, S_ISUID},
    R_OK, W_OK, X_OK,
};

pub trait FileQueries {
    fn metadata(&self, path: &[u8], follow: bool) -> Option<Stat>;
    fn access(&self, path: &[u8], mode: u32) -> bool;
    fn is_terminal(&self, fd: i32) -> bool;
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidExpression;

pub fn evaluate(
    args: &[&[u8]],
    bracket: bool,
    files: &impl FileQueries,
    collate: &impl Fn(&[u8], &[u8]) -> Ordering,
) -> Result<bool, InvalidExpression> {
    let args = if bracket {
        args.strip_suffix(&[b"]".as_slice()]).ok_or(InvalidExpression)?
    } else {
        args
    };
    match args {
        [] => Ok(false),
        [word] => Ok(!word.is_empty()),
        [b"!", word] => Ok(word.is_empty()),
        [op, word] => unary(op, word, files).ok_or(InvalidExpression),
        [left, op, right] => match binary(left, op, right, files, collate) {
            Some(result) => result,
            None if *left == b"!" => evaluate(&args[1..], false, files, collate).map(|value| !value),
            None => Err(InvalidExpression),
        },
        [b"!", _, _, _] => evaluate(&args[1..], false, files, collate).map(|value| !value),
        _ => Err(InvalidExpression),
    }
}

fn unary(op: &[u8], word: &[u8], files: &impl FileQueries) -> Option<bool> {
    let mode = match op {
        b"-n" => return Some(!word.is_empty()),
        b"-z" => return Some(word.is_empty()),
        b"-t" => return Some(descriptor(word).is_some_and(|fd| files.is_terminal(fd))),
        b"-r" => return Some(files.access(word, R_OK)),
        b"-w" => return Some(files.access(word, W_OK)),
        b"-x" => return Some(files.access(word, X_OK)),
        b"-b" => S_IFBLK,
        b"-c" => S_IFCHR,
        b"-d" => S_IFDIR,
        b"-f" => S_IFREG,
        b"-h" | b"-L" => S_IFLNK,
        b"-p" => S_IFIFO,
        b"-S" => S_IFSOCK,
        b"-e" | b"-g" | b"-s" | b"-u" => 0,
        _ => return None,
    };
    Some(files.metadata(word, mode != S_IFLNK).is_some_and(|stat| match op {
        b"-e" => true,
        b"-g" => stat.st_mode & S_ISGID != 0,
        b"-s" => stat.st_size > 0,
        b"-u" => stat.st_mode & S_ISUID != 0,
        _ => stat.st_mode & S_IFMT == mode,
    }))
}

fn binary(
    left: &[u8], op: &[u8], right: &[u8], files: &impl FileQueries,
    collate: &impl Fn(&[u8], &[u8]) -> Ordering,
) -> Option<Result<bool, InvalidExpression>> {
    let result = match op {
        b"=" => left == right,
        b"!=" => left != right,
        b"<" => collate(left, right) == Less,
        b">" => collate(left, right) == Greater,
        b"-ef" | b"-nt" | b"-ot" => {
            let left = files.metadata(left, true);
            let right = files.metadata(right, true);
            match (left, right) {
                (Some(left), Some(right)) => match op {
                    b"-ef" => (left.st_dev, left.st_ino) == (right.st_dev, right.st_ino),
                    b"-nt" => modified(&left) > modified(&right),
                    _ => modified(&left) < modified(&right),
                },
                (Some(_), None) => op == b"-nt",
                (None, Some(_)) => op == b"-ot",
                (None, None) => false,
            }
        }
        b"-eq" | b"-ne" | b"-gt" | b"-ge" | b"-lt" | b"-le" => {
            let Some(order) = integer_order(left, right) else {
                return Some(Err(InvalidExpression));
            };
            match op {
                b"-eq" => order == Equal,
                b"-ne" => order != Equal,
                b"-gt" => order == Greater,
                b"-ge" => order != Less,
                b"-lt" => order == Less,
                _ => order != Greater,
            }
        }
        _ => return None,
    };
    Some(Ok(result))
}

fn modified(stat: &Stat) -> (i64, i32) {
    (stat.st_mtim.tv_sec, stat.st_mtim.tv_nsec)
}

fn integer(word: &[u8]) -> Option<(bool, &[u8])> {
    let (negative, digits) = match word.trim_ascii() {
        [b'-', digits @ ..] => (true, digits),
        [b'+', digits @ ..] => (false, digits),
        digits => (false, digits),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let first = digits.iter().position(|&digit| digit != b'0').unwrap_or(digits.len());
    let digits = &digits[first..];
    Some((negative && !digits.is_empty(), digits))
}

pub(crate) fn integer_order(left: &[u8], right: &[u8]) -> Option<Ordering> {
    let (left_negative, left) = integer(left)?;
    let (right_negative, right) = integer(right)?;
    let magnitude = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
    Some(match left_negative.cmp(&right_negative) {
        Equal if left_negative => magnitude.reverse(),
        Equal => magnitude,
        signs => signs.reverse(),
    })
}

fn descriptor(word: &[u8]) -> Option<i32> {
    let (negative, digits) = integer(word)?;
    if negative {
        return None;
    }
    digits.iter().try_fold(0i32, |fd, digit| {
        fd.checked_mul(10)?.checked_add(i32::from(digit - b'0'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluate(args: &[&[u8]], bracket: bool, files: &Files) -> Result<bool, InvalidExpression> {
        super::evaluate(args, bracket, files, &<[u8]>::cmp)
    }

    struct Files;
    impl FileQueries for Files {
        fn metadata(&self, path: &[u8], follow: bool) -> Option<Stat> {
            let mut stat = Stat::default();
            match path {
                b"file" | b"link" if follow || path == b"file" => {
                    stat.st_mode = S_IFREG | S_ISUID;
                    stat.st_ino = 1;
                    stat.st_size = 32;
                    stat.st_mtim.tv_nsec = 20;
                }
                b"link" => stat.st_mode = S_IFLNK,
                b"older" => {
                    stat.st_mode = S_IFREG;
                    stat.st_ino = 2;
                    stat.st_mtim.tv_nsec = 19;
                }
                _ => return None,
            }
            Some(stat)
        }

        fn access(&self, path: &[u8], mode: u32) -> bool {
            path == b"file" && mode == R_OK
        }

        fn is_terminal(&self, fd: i32) -> bool {
            fd == 2
        }
    }

    #[test]
    fn argument_count_selects_the_operator_before_operand_spelling() {
        assert_eq!(evaluate(&[], false, &Files), Ok(false));
        assert_eq!(evaluate(&[b"!"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"--"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"!", b"="], false, &Files), Ok(false));
        assert_eq!(evaluate(&[b"!", b"=", b"!"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"!", b"=", b"!", b"]"], true, &Files), Ok(true));
        assert_eq!(evaluate(&[b"!", b"-z", b"nonempty"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"!", b"a", b"=", b"b"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"]".as_slice()], true, &Files), Ok(false));
        assert_eq!(evaluate(&[b"word"], true, &Files), Err(InvalidExpression));
    }

    #[test]
    fn decimal_comparison_uses_sign_and_magnitude_without_overflow() {
        let negative = b"-10000000000000000000000000000";
        let smaller_negative = b"-10000000000000000000000000001";
        assert_eq!(evaluate(&[negative, b"-gt", smaller_negative], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"-000", b"-eq", b"+0"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"+", b"-eq", b"0"], false, &Files), Err(InvalidExpression));
        assert_eq!(evaluate(&[b"-t", b"002"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"-t", b"-2"], false, &Files), Ok(false));
        assert_eq!(evaluate(&[b"-t", b"2147483650"], false, &Files), Ok(false));
    }

    #[test]
    fn file_operators_distinguish_link_identity_timestamp_and_access() {
        assert_eq!(evaluate(&[b"-L", b"link"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"-f", b"link"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"link", b"-ef", b"file"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"file", b"-nt", b"older"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"missing", b"-ot", b"file"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"missing", b"-nt", b"file"], false, &Files), Ok(false));
        assert_eq!(evaluate(&[b"missing", b"-ef", b"missing"], false, &Files), Ok(false));
        assert_eq!(evaluate(&[b"-r", b"file"], false, &Files), Ok(true));
        assert_eq!(evaluate(&[b"-w", b"file"], false, &Files), Ok(false));
    }
}
