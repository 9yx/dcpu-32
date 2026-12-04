//! Integer and byte-range operations exported by the OEM USER module.
use crate::Error;

/// USER.376 scales a signed coordinate using a double-width product.
pub fn mul_div(value: i32, multiplier: i32, divisor: i32) -> Result<i32, Error> {
    if divisor == 0 {
        return Ok(value);
    }
    // The OEM shifts the divisor logically, adds the bias, then divides as signed.
    let bias = i64::from((divisor as u32) >> 1);
    let product = i64::from(value) * i64::from(multiplier);
    i32::try_from((product + bias) / i64::from(divisor)).map_err(|_| Error::InvalidParameter)
}

pub fn min_signed(left: i32, right: i32) -> i32 {
    left.min(right)
}

pub fn max_signed(left: i32, right: i32) -> i32 {
    left.max(right)
}

/// USER.526 fills bytes with the low byte and leaves the full value in the result.
pub fn fill_bytes(destination: &mut [u8], count: u32, value: u32) -> Result<u32, Error> {
    destination.get_mut(..count as usize).ok_or(Error::InvalidParameter)?.fill(value as u8);
    Ok(value)
}

/// USER.365 for two ranges in the same address space, including overlapping ranges.
pub fn move_bytes(memory: &mut [u8], source: u32, destination: u32, count: u32) -> Result<(), Error> {
    if count == 0 {
        return Ok(());
    }
    let source_end = source.checked_add(count).ok_or(Error::InvalidParameter)? as usize;
    let destination_end = destination.checked_add(count).ok_or(Error::InvalidParameter)? as usize;
    if source_end > memory.len() || destination_end > memory.len() {
        return Err(Error::InvalidParameter);
    }
    memory.copy_within(source as usize..source_end, destination as usize);
    Ok(())
}
