use dcpu32_win_user::{pmwin::{Message, Paint, PostStamp, RectL, Thread, PM_REMOVE}, Point};

#[test]
fn rects_use_signed_word_geometry_and_preserve_pm_empty_cases() {
    let rect = RectL::new(10, 20, 30, 40);
    let wide = RectL::new(65546, 65556, 65566, 65576);
    let flat = RectL::new(5, 6, 5, 10);
    let inverted = RectL::new(90, 100, 80, 40);
    let partial = RectL::new(20, 30, 40, 50);
    assert!(flat.equal(inverted));
    assert!(rect.equal(wide));
    assert!(wide.contains(Point::new(10, 20)));
    assert!(!rect.contains(Point::new(30, 25)));
    assert!(!rect.contains(Point::new(15, 40)));
    assert_eq!(rect.offset(3, -4), RectL::new(13, 16, 33, 36));
    assert_eq!(RectL::new(32767, 80000, 65537, -80000).offset(1, 0),
        RectL::new(-32768, 14464, 2, -14464));
    assert_eq!(rect.inflate(2, -3), RectL::new(8, 23, 32, 37));
    assert_eq!(rect.intersection(RectL::new(30, 20, 35, 40)), RectL::EMPTY);
    assert_eq!(wide.intersection(partial), RectL::new(20, 30, 30, 40));
    assert_eq!(flat.union(inverted), inverted);
    assert_eq!(wide.union(partial), RectL::new(10, 20, 40, 50));
    assert_eq!(rect.subtract(wide), RectL::EMPTY);
    assert_eq!(wide.subtract(RectL::new(5, 20, 20, 40)), RectL::new(20, 20, 30, 40));
    assert_eq!(wide.subtract(partial), rect);
    assert_eq!(flat.subtract(rect), flat);
}

#[test]
fn queue_filter_preserves_order_and_handles_expire() {
    let mut messages = [Message::default(); 10];
    let mut thread = Thread::new(&mut messages);
    let anchor = thread.initialize(1);
    assert_ne!(anchor, 0);
    assert_eq!(thread.initialize(0), anchor);
    assert_eq!(thread.create_queue(anchor, -1), 0);
    assert_eq!(thread.create_queue(anchor, 11), 0);
    let queue = thread.create_queue(anchor, 0);
    assert_ne!(queue, 0);
    assert_eq!(thread.last_message(anchor).unwrap().time, 0);
    assert_eq!(thread.create_queue(anchor, 1), 0);
    let stamp = PostStamp { time: 4, x: 5, y: -6 };
    for id in 10..20 {
        assert!(thread.post(queue, id, u32::from(id), 2, stamp));
    }
    assert!(!thread.post(queue, 20, 0, 0, stamp));
    assert_eq!(thread.peek(anchor, 0, 19, 10, 0), None);
    assert_eq!(thread.peek(anchor, 0, 18, 10, 0).unwrap().id, 19);
    assert_eq!(thread.peek(anchor, 0, 19, 11, 0).unwrap().id, 10);
    let peek = thread.peek(anchor, 0, 14, 14, 0).unwrap();
    let last = thread.last_message(anchor).unwrap();
    assert_eq!((last.time, last.x, last.y), (4, 5, -6));
    assert_eq!(thread.peek(anchor, 0, 21, 21, PM_REMOVE), None);
    assert_eq!(thread.last_message(anchor).unwrap().time, 4);
    assert_eq!(peek, Message { window: 0, id: 14, param1: 14, param2: 2, time: 4, x: 5, y: -6 });
    assert_eq!(thread.peek(anchor, 0, 14, 14, PM_REMOVE), Some(peek));
    assert!(thread.terminate(anchor));
    let ids: Vec<_> = std::iter::from_fn(|| thread.peek(anchor, 0, 0, 0, PM_REMOVE))
        .map(|message| message.id).collect();
    assert_eq!(ids, [10, 11, 12, 13, 15, 16, 17, 18, 19]);
    assert!(thread.destroy_queue(queue));
    assert!(!thread.post(queue, 10, 0, 0, stamp));
    assert_eq!(thread.peek(anchor, 0, 0, 0, 0), None);
    let next = thread.initialize(0);
    assert_eq!(next, anchor);
    assert_ne!(thread.create_queue(next, 1), queue);
}

#[test]
fn paint_preserves_the_presentation_state_on_failure() {
    use dcpu32_gpi::{Gpi, Rect, Rgb};

    let mut pels = [0; 16];
    let mut ps = Gpi::new(&mut pels, 4, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let clip = Rect::new(1, 0, 4, 4);
    ps.set_clip(clip).unwrap();
    let foreground = ps.foreground();
    let mut paint = Paint::new(&mut ps);

    assert_eq!(paint.begin(1, 7, || None), None);
    assert_eq!(paint.presentation_space().save_depth(), 0);
    let damage = RectL::new(0, 1, 3, 4);
    assert_eq!(paint.begin(1, 7, || Some(damage)), Some(damage));
    assert_eq!(paint.presentation_space().clip(), Rect::new(1, 1, 3, 4));
    assert!(!paint.end(2, |_, _, _| panic!("another queue cannot finish the paint")));
    paint.presentation_space().set_foreground(-2).unwrap();
    assert!(!paint.end(1, |hwnd, bounds, _| {
        assert_eq!((hwnd, bounds), (7, damage));
        false
    }));
    assert_eq!(paint.presentation_space().clip(), clip);
    assert_eq!(paint.presentation_space().foreground(), foreground);
    assert_eq!(paint.presentation_space().save_depth(), 0);
}

#[test]
fn paint_preserves_the_hole_between_update_rectangles() {
    use dcpu32_gpi::{region::Region, Gpi, Point, Rect, Rgb};

    let mut pels = [0; 4];
    let mut ps = Gpi::new(&mut pels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut paint = Paint::new(&mut ps);
    let clip = Box::new(Region::from_disjoint_rects(
        [Rect::new(0, 0, 1, 1), Rect::new(3, 0, 4, 1)].into_iter(),
    ).unwrap());
    assert_eq!(paint.begin_region(1, 7, || Some(clip)), Some(RectL::new(0, 0, 4, 1)));
    let ps = paint.presentation_space();
    ps.fill_device_rectangle(Rect::new(0, 0, 4, 1), -2).unwrap();
    assert_eq!(ps.pel_at(Point::new(0, 0)), Ok(Rgb::WHITE));
    assert!(ps.pel_at(Point::new(1, 0)).is_err());
    assert_eq!(ps.pel_at(Point::new(3, 0)), Ok(Rgb::WHITE));
    assert!(paint.end(1, |_, _, ps| ps.paint_damage_clip().unwrap().rectangles().count() == 2));
    assert_eq!(paint.presentation_space().pel_at(Point::new(1, 0)), Ok(Rgb::BLACK));
    assert!(paint.presentation_space().paint_damage_clip().is_none());
}

#[test]
#[ignore = "requires PMWIN_499_DLL with original OS/2 1.10 (4.99) PMWIN.DLL"]
fn archive_export_names_match() {
    let bytes = std::fs::read(std::env::var_os("PMWIN_499_DLL").unwrap()).unwrap();
    let exports = dcpu32_ne_resources::os2::Exports::open(&bytes).unwrap();
    assert_eq!(exports.module, b"PMWIN");
    let rows = include_str!("../../pmwin-exports.tsv").lines().skip(1);
    assert_eq!(rows.clone().count(), 321);
    for row in rows {
        let mut fields = row.split('\t');
        let ordinal = fields.next().unwrap().parse().unwrap();
        let symbol = fields.next().unwrap();
        assert_eq!(exports.named_entry(symbol.as_bytes()).unwrap().unwrap().ordinal, ordinal);
    }
}

#[test]
fn window_slots_keep_their_limit_and_reuse_a_destroyed_slot() {
    use dcpu32_win_user::pmwin::{WindowPos, HWND_OBJECT, WINDOW_CAPACITY};

    extern "C" fn procedure(_: &mut Thread<'_>, _: u32, _: u32, _: usize, _: usize) -> usize { 0 }

    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let first = HWND_OBJECT + 1;
    let replacement = first + WINDOW_CAPACITY as u32;
    for hwnd in first..replacement {
        assert!(thread.remember_window(hwnd, HWND_OBJECT, procedure, WindowPos::default(), 0));
    }
    assert!(!thread.remember_window(replacement, HWND_OBJECT, procedure, WindowPos::default(), 0));
    assert!(thread.begin_window_destruction(first));
    thread.end_window_destruction(first, true);
    assert!(thread.remember_window(replacement, HWND_OBJECT, procedure, WindowPos::default(), 0));
    assert!(thread.window_proc(first).is_none());
    assert!(thread.window_proc(replacement).is_some());
}

#[test]
fn nested_remote_send_restores_the_receiving_context() {
    use dcpu32_win_user::pmwin::{WindowPos, HWND_OBJECT};

    extern "C" fn receiver(thread: &mut Thread<'_>, hwnd: u32, id: u32, _: usize, _: usize) -> usize {
        assert!(thread.in_send_message());
        if id == 1 {
            assert_eq!(thread.dispatch_sent(hwnd, 2, 0, 0), 2);
            assert!(thread.in_send_message());
        }
        id as usize
    }

    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    let hwnd = 3;
    assert!(thread.remember_window(hwnd, HWND_OBJECT, receiver, WindowPos::default(), 0));
    assert!(!thread.in_send_message());
    assert_eq!(thread.dispatch_sent(hwnd, 1, 0, 0), 1);
    assert!(!thread.in_send_message());
}


#[test]
fn native_window_dispatch_resolves_each_invocation_in_the_owning_thread() {
    use dcpu32_win_user::pmwin::{Thread, WindowPos, WindowProc, HWND_OBJECT};
    use std::sync::atomic::{AtomicBool, Ordering};

    static REPLACED: AtomicBool = AtomicBool::new(false);
    extern "C" fn original(_: &mut Thread<'_>, _: u32, _: u32, _: usize, _: usize) -> usize { 1 }
    extern "C" fn replacement(_: &mut Thread<'_>, _: u32, _: u32, _: usize, _: usize) -> usize { 2 }
    fn resolve(_: u32) -> Option<WindowProc> {
        Some(if REPLACED.load(Ordering::Relaxed) { replacement } else { original })
    }
    let mut buffer = [];
    let mut thread = Thread::new(&mut buffer);
    thread.resolve_window_procedures(resolve);
    assert!(thread.remember_window(100, HWND_OBJECT, original, WindowPos::default(), 0));
    assert_eq!(thread.dispatch_sent(100, 1, 0, 0), 1);
    REPLACED.store(true, Ordering::Relaxed);
    assert_eq!(thread.dispatch_sent(100, 1, 0, 0), 2);
    assert_eq!(thread.dispatch_sent(101, 1, 0, 0), 0);
    assert!(thread.begin_window_destruction(100));
    assert_eq!(thread.next_destroying_window(100, 0).unwrap().1 as usize, replacement as WindowProc as usize);
    thread.end_window_destruction(100, true);
    assert_eq!(thread.dispatch_sent(100, 1, 0, 0), 0);
}
