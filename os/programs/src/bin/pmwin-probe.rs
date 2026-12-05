#![no_std]
#![no_main]

use dcpu32_programs::{gpi_files::NativeModule, io::{number, write_all}, startup::Startup};
use dcpu32_win_user::pmwin::{Message, PostStamp, Thread, PM_REMOVE};
use dcpu32_win_user::Point;

dcpu32_programs::entry!(run);

fn check(dll: &NativeModule<'_>) -> Result<(), u32> {
    let entry = |ordinal, name: &[u8]| {
        let address = dll.entry_by_ordinal(ordinal).ok_or(u32::from(ordinal))?;
        (dll.entry(name) == Some(address)).then_some(address).ok_or(u32::from(ordinal))
    };
    let initialize: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(246, b"WININITIALIZE")?) };
    let create: extern "C" fn(&mut Thread<'_>, u32, i32) -> u32 =
        unsafe { core::mem::transmute(entry(58, b"WINCREATEMSGQUEUE")?) };
    let post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32 =
        unsafe { core::mem::transmute(entry(70, b"WINPOSTQUEUEMSG")?) };
    let peek: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32 =
        unsafe { core::mem::transmute(entry(66, b"WINPEEKMSG")?) };
    let destroy: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(59, b"WINDESTROYMSGQUEUE")?) };
    let terminate: extern "C" fn(&mut Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(247, b"WINTERMINATE")?) };
    let query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(entry(71, b"WINQUERYMSGPOS")?) };
    let query_time: extern "C" fn(&Thread<'_>, u32) -> u32 =
        unsafe { core::mem::transmute(entry(72, b"WINQUERYMSGTIME")?) };

    let mut storage = [Message::default(); 2];
    let mut thread = Thread::new(&mut storage);
    let anchor = initialize(&mut thread, 0);
    let queue = create(&mut thread, anchor, 2);
    let mut message = Message::default();
    let mut point = Point::new(1, 1);
    let stamp = PostStamp { time: 42, x: -3, y: 7 };
    macro_rules! expect {
        ($condition:expr) => {
            if !$condition {
                return Err(line!());
            }
        };
    }

    expect!(anchor != 0 && queue != 0);
    expect!(query_time(&thread, anchor) == 0);
    expect!(query_pos(&thread, anchor, Some(&mut point)) == 1);
    expect!(point == Point::new(0, 0));
    expect!(post(&mut thread, queue, 0x401, 1, 2, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x402, 3, 4, &stamp) == 1);
    expect!(post(&mut thread, queue, 0x403, 5, 6, &stamp) == 0);
    expect!(terminate(&mut thread, anchor) == 1);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x401, PM_REMOVE) == 0);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x402, 0) == 1);
    expect!(query_time(&thread, anchor) == 42);
    expect!(query_pos(&thread, anchor, Some(&mut point)) == 1);
    expect!(point == Point::new(-3, 7));
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0x402, 0x402, PM_REMOVE) == 1);
    expect!(message == (Message { window: 0, id: 0x402, param1: 3, param2: 4, time: 42, x: -3, y: 7 }));
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 1);
    expect!(message.id == 0x401);
    expect!(peek(&mut thread, anchor, Some(&mut message), 0, 0, 0, PM_REMOVE) == 0);
    expect!(destroy(&mut thread, queue) == 1);
    expect!(post(&mut thread, queue, 0x401, 0, 0, &stamp) == 0);
    expect!(terminate(&mut thread, anchor) == 1);
    Ok(())
}

fn run(_: &Startup<'_>) -> i32 {
    let failure = match NativeModule::open(b"PMWIN", b"/native") {
        Ok(dll) => match check(&dll) {
            Ok(()) => return i32::from(write_all(1, b"native PMWIN queue passed\n").is_err()),
            Err(check) => (b"native PMWIN check " as &[u8], check),
        },
        Err(errno) => (b"native PMWIN load error " as &[u8], errno),
    };
    let mut digits = [0; 20];
    let _ = write_all(1, failure.0);
    let _ = write_all(1, number(u64::from(failure.1), &mut digits));
    let _ = write_all(1, b"\n");
    1
}
