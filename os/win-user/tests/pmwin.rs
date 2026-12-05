use dcpu32_win_user::pmwin::{Message, PostStamp, Thread, PM_REMOVE};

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
