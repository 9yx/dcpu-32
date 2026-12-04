//! VirtIO-9p mount-tag discovery and queue exchange for the archive service.
use dcpu32_os_abi::{vm::{P9_DMA_START, P9_MMIO}, ARCHIVE_FRAME_MAX};
use dcpu32_user::{
    ninep::{ArchiveFrame, HostNodes, HostShare},
    virtio::Driver,
    EIO, ENODEV,
};

// One ring page and room for both halves of a maximum-size exchange.
const DMA_BYTES: u32 = (4096 + 2 * ARCHIVE_FRAME_MAX as u32).next_multiple_of(4096);

static mut DRIVER: Option<Driver> = None;
static mut FRAME: ArchiveFrame = ArchiveFrame::ZERO;
static mut NODES: HostNodes = HostNodes::new();

pub fn connect() -> Result<Option<HostShare<'static>>, u32> {
    let driver = match Driver::new(P9_MMIO, P9_DMA_START, DMA_BYTES, 9, 1, 1) {
        Ok(driver) => driver,
        Err(ENODEV) => return Ok(None),
        Err(error) => return Err(error),
    };
    // Config starts with le16 tag_len followed by exactly tag_len bytes.
    let config = (P9_MMIO + 0x100) as *const u8;
    if driver.features() & 1 == 0
        || unsafe { config.cast::<u16>().read_volatile() } != 4
        || !(0..4).all(|i| unsafe { config.add(2 + i).read_volatile() } == b"host"[i])
    {
        return Err(ENODEV);
    }
    // This service has one thread, one driver and one synchronous request at a time.
    unsafe {
        core::ptr::addr_of_mut!(DRIVER).write(Some(driver));
        HostShare::connect(
            &mut (*core::ptr::addr_of_mut!(FRAME)).0.bytes,
            exchange,
            &mut *core::ptr::addr_of_mut!(NODES),
        )
        .map(Some)
    }
}

fn exchange(frame: &mut [u8], length: usize) -> Result<usize, u32> {
    let driver = unsafe { &mut *core::ptr::addr_of_mut!(DRIVER) }
        .as_mut()
        .ok_or(ENODEV)?;
    driver.post(0, frame.get(..length).ok_or(EIO)?, frame.len())?;
    driver.complete(0, frame)?.ok_or(EIO)
}
