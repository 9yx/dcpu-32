//! Input and sound device adapters owned exclusively by the graphics service loop.
use dcpu32_os_abi::vm::*;
use dcpu32_user::{virtio::Driver, EAGAIN, EINVAL, EIO, ENODEV};

static mut INPUT: Option<Driver> = None;
static mut AUDIO: Option<Playback> = None;

pub fn initialize_input() -> Result<(), u32> {
    let mut device = Driver::new(INPUT_MMIO, INPUT_DMA_START, 8192, 18, 2, 0)?;
    // Select EV_BITS / EV_KEY and check the returned bitmap size before use.
    let config = (INPUT_MMIO + 0x100) as *mut u8;
    unsafe {
        config.write_volatile(0x11);
        config.add(1).write_volatile(1);
        if config.add(2).read_volatile() == 0 {
            return Err(ENODEV);
        }
    }
    device.post(0, &[], 8)?;
    unsafe {
        core::ptr::addr_of_mut!(INPUT).write(Some(device));
    }
    Ok(())
}

pub fn read_input(output: &mut [u8]) -> Result<usize, u32> {
    if output.is_empty() {
        return Ok(0);
    }
    if output.len() < 8 {
        return Err(EINVAL);
    }
    let input = unsafe { &mut *core::ptr::addr_of_mut!(INPUT) }
        .as_mut()
        .ok_or(ENODEV)?;
    let mut n = 0;
    for event in output.chunks_exact_mut(8) {
        match input.complete(0, event)? {
            Some(8) => {
                n += 8;
                input.post(0, &[], 8)?;
            }
            None => break,
            _ => return Err(EIO),
        }
    }
    if n == 0 {
        Err(EAGAIN)
    } else {
        Ok(n)
    }
}

struct Playback {
    device: Driver,
    pending: bool,
}

fn control(driver: &mut Driver, words: &[u32]) -> Result<(), u32> {
    let mut req = [0; 24];
    for (dst, word) in req.chunks_exact_mut(4).zip(words) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let mut status = [0; 4];
    if driver.request(0, &req[..words.len() * 4], &mut status)? != 4
        || u32::from_le_bytes(status) != 0x8000
    {
        return Err(EIO);
    }
    Ok(())
}

pub fn initialize_audio() -> Result<(), u32> {
    let mut device = Driver::new(SND_MMIO, SND_DMA_START, 32768, 25, 4, 0)?;
    if device.read_config(4) == 0 {
        return Err(ENODEV);
    }
    let mut info = [0; 36];
    let mut query = [0; 16];
    for (dst, value) in query.chunks_exact_mut(4).zip([0x100u32, 0, 1, 32]) {
        dst.copy_from_slice(&value.to_le_bytes());
    }
    if device.request(0, &query, &mut info)? != 36
        || info[..4] != 0x8000u32.to_le_bytes()
        || info[12] & (1 << 5) == 0
        || info[20] & (1 << 7) == 0
        || info[28] != 0
        || info[29] > 2
        || info[30] < 2
    {
        return Err(ENODEV);
    }
    control(&mut device, &[0x101, 0, 65536, 4096, 0, 0x00070502])?;
    control(&mut device, &[0x102, 0])?;
    control(&mut device, &[0x104, 0])?;
    unsafe {
        core::ptr::addr_of_mut!(AUDIO).write(Some(Playback {
            device,
            pending: false,
        }));
    }
    Ok(())
}

pub fn write_audio(bytes: &[u8]) -> Result<usize, u32> {
    if bytes.is_empty() {
        return Ok(0);
    }
    let len = bytes.len().min(4096) & !3;
    if len == 0 {
        return Err(EINVAL);
    }
    let audio = unsafe { &mut *core::ptr::addr_of_mut!(AUDIO) }
        .as_mut()
        .ok_or(ENODEV)?;
    let mut status = [0; 8];
    if audio.pending {
        let n = audio.device.complete(2, &mut status)?.ok_or(EAGAIN)?;
        audio.pending = false;
        if n != 8 || status[..4] != 0x8000u32.to_le_bytes() {
            return Err(EIO);
        }
    }
    match audio.device.request_checked_parts(
        2,
        &[&[0; 4], &bytes[..len]],
        &mut [&mut status],
        |data| {
            if data.len() == 8 && data[..4] == 0x8000u32.to_le_bytes() {
                Ok(())
            } else {
                Err(EIO)
            }
        },
    ) {
        Ok(_) => Ok(len),
        // The DMA buffer owns these frames. Later writes wait for its completion.
        Err(EAGAIN) => {
            audio.pending = true;
            Ok(len)
        }
        Err(err) => Err(err),
    }
}
