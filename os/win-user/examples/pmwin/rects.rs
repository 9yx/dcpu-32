use dcpu32_win_user::{pmwin::RectL, Point};

#[link_section = ".text.os2.159"]
#[no_mangle]
pub extern "C" fn WINSETRECTEMPTY(_anchor: u32, destination: &mut RectL) -> u32 {
    *destination = RectL::EMPTY;
    1
}

#[link_section = ".text.os2.160"]
#[no_mangle]
pub extern "C" fn WINSETRECT(
    _anchor: u32, destination: &mut RectL, left: i32, bottom: i32, right: i32, top: i32,
) -> u32 {
    *destination = RectL::new(left, bottom, right, top).word_coordinates();
    1
}

// Binary operations take raw pointers so the destination can alias a source.
#[link_section = ".text.os2.161"]
#[no_mangle]
pub unsafe extern "C" fn WINCOPYRECT(
    _anchor: u32, destination: *mut RectL, source: *const RectL,
) -> u32 {
    let value = unsafe { source.read() };
    unsafe { destination.write(value) };
    1
}

#[link_section = ".text.os2.162"]
#[no_mangle]
pub extern "C" fn WINISRECTEMPTY(_anchor: u32, rect: &RectL) -> u32 {
    u32::from(rect.is_empty())
}

#[link_section = ".text.os2.163"]
#[no_mangle]
pub extern "C" fn WINEQUALRECT(_anchor: u32, left: &RectL, right: &RectL) -> u32 {
    u32::from(left.equal(*right))
}

#[link_section = ".text.os2.164"]
#[no_mangle]
pub extern "C" fn WINPTINRECT(_anchor: u32, rect: &RectL, point: &Point) -> u32 {
    u32::from(rect.contains(*point))
}

#[link_section = ".text.os2.165"]
#[no_mangle]
pub extern "C" fn WINOFFSETRECT(_anchor: u32, rect: &mut RectL, x: i32, y: i32) -> u32 {
    *rect = rect.offset(x, y);
    1
}

#[link_section = ".text.os2.166"]
#[no_mangle]
pub extern "C" fn WININFLATERECT(_anchor: u32, rect: &mut RectL, x: i32, y: i32) -> u32 {
    *rect = rect.inflate(x, y);
    1
}

#[link_section = ".text.os2.167"]
#[no_mangle]
pub unsafe extern "C" fn WININTERSECTRECT(
    _anchor: u32, destination: *mut RectL, left: *const RectL, right: *const RectL,
) -> u32 {
    let result = unsafe { left.read().intersection(right.read()) };
    unsafe { destination.write(result) };
    u32::from(!result.is_empty())
}

#[link_section = ".text.os2.168"]
#[no_mangle]
pub unsafe extern "C" fn WINUNIONRECT(
    _anchor: u32, destination: *mut RectL, left: *const RectL, right: *const RectL,
) -> u32 {
    let result = match (unsafe { left.as_ref() }, unsafe { right.as_ref() }) {
        (Some(left), Some(right)) => left.union(*right),
        (Some(rect), None) | (None, Some(rect)) => rect.word_coordinates(),
        (None, None) => RectL::EMPTY,
    };
    unsafe { destination.write(result) };
    u32::from(!result.is_empty())
}

#[link_section = ".text.os2.169"]
#[no_mangle]
pub unsafe extern "C" fn WINSUBTRACTRECT(
    _anchor: u32, destination: *mut RectL, left: *const RectL, right: *const RectL,
) -> u32 {
    let result = unsafe { left.read().subtract(right.read()) };
    unsafe { destination.write(result) };
    u32::from(!result.is_empty())
}

#[link_section = ".text.os2.170"]
#[no_mangle]
pub extern "C" fn WINMAKERECT(_anchor: u32, rect: &mut RectL) -> u32 {
    *rect = rect.word_coordinates();
    1
}

/// A nonempty input must point to a writable array of `count` points.
#[link_section = ".text.os2.171"]
#[no_mangle]
pub unsafe extern "C" fn WINMAKEPOINTS(_anchor: u32, points: *mut Point, count: u32) -> u32 {
    let count = count as usize;
    if count > isize::MAX as usize / core::mem::size_of::<Point>() || (count != 0 && points.is_null()) {
        return 0;
    }
    for index in 0..count {
        let point = unsafe { points.add(index) };
        let wide = unsafe { point.read() };
        unsafe { point.write(Point::new(wide.x as i16 as i32, wide.y as i16 as i32)) };
    }
    1
}
