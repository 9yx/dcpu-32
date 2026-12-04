//! Process-local, allocator-free GDI drawing and 32-bit device contexts.
#![no_std]
#![forbid(unsafe_code)]

mod bitmap_packet;
pub use bitmap_packet::decode_bitmap_packet;
mod call_frame;
mod color;
mod context;
mod driver_dispatch;
mod driver_raster;
mod environment;
pub mod font;
mod geometry;
pub mod metafile;
mod objects;
mod priority_queue;
mod raster;
pub use raster::SurfaceSnapshot;
mod region;
mod shapes;
pub mod spool;
mod surface;
mod text;
mod wide_pen;

pub use call_frame::{gdi_farframe, gdi_init_app, LocalHeap};
pub use color::{ColorRef, Rop2, Rop3};
pub use context::dc::{CoordinateSpace, DcLockOperation, StateValue, StateVariable, Translation};
pub use context::device::{
    DeviceActivation, DeviceCap, DeviceOpenMode, DeviceProfile, DeviceRequest, DeviceTarget,
    DriverColor,
};
pub use context::escape::{AbortProcedure, EscapeDriver, EscapeRequest, EscapeResult};
pub use context::lifecycle::DeviceLifecycleError;
pub use context::{
    BackgroundMode, BitmapHandle, BrushHandle, DcHandle, FillMode, FontHandle, Gdi, Hatch, Object,
    PenHandle, RegionHandle, RelAbs, StretchBltMode,
};
pub use driver_dispatch::{
    brute, DriverBitBlt, DriverBrush, DriverInterval, DriverObjectKind, DriverOutput, DriverPen,
    DriverPixelWrite, DriverPrimitive, DriverRealization, DriverReply, DriverRequest,
    DriverSpanInk, DriverString, GdiRasterDriver, RasterDriver, RealizedDriverObject,
};
pub use driver_raster::{
    dm_scan_lr, dm_transpose, BruteEntry, RectStuffOperation, ScanStyle, WordSetting,
};
pub use geometry::{line_dda, mul_div, DeviceMetrics, MapMode, Mapping, Point, Rect};
pub use objects::{
    BitmapBits, BitmapInfo, BrushStyle, EnumObjectKind, LogBrush, LogPen, ObjectInfo, PenStyle,
};
pub use priority_queue::{PriorityQueueEntry, PriorityQueueHandle, PriorityQueues};
pub use region::{CombineMode, Region, RegionKind};
pub use surface::RasterView;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidHandle,
    InvalidParameter,
    InUse,
    Capacity,
    Overflow,
    ScratchTooSmall,
    Aborted,
}

#[cfg(test)]
mod tests;
