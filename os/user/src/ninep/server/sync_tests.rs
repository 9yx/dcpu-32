extern crate std;

use super::{Create, DirectoryEntry, Qid, Session, Tree};
use crate::{
    ninep::{Client, Walk},
    stat::{Stat, S_IFCHR, S_IFDIR, S_IFREG},
    SharedExtent, EBADF, EINVAL, EIO, ENOENT, ENOSPC, EOPNOTSUPP, O_APPEND, O_RDONLY, O_RDWR, O_WRONLY,
};

// 9P2000.L wire bits, independent of the guest's fcntl constants.
const DATA_SYNC: u32 = 0o00010000;
const FULL_SYNC: u32 = 0o04000000;

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    SharedExtent { acquire: bool, writable: bool },
    ReleaseExtent,
    WriteExtent(core::ops::Range<u32>),
    Allocate(core::ops::Range<u64>),
    Write(u64, usize),
    Append(usize),
    Sync(bool),
}

#[derive(Clone, Copy)]
enum Node {
    Root,
    File,
    Device,
}

struct TestTree {
    effects: std::vec::Vec<Effect>,
}

impl Tree for TestTree {
    type Node = Node;

    fn attach(&mut self, _: &[u8], _: u32, _: &[u8]) -> Result<Node, u32> {
        Ok(Node::Root)
    }

    fn walk(&mut self, _: Node, name: &[u8]) -> Result<Node, u32> {
        match name {
            b"file" => Ok(Node::File),
            b"device" => Ok(Node::Device),
            _ => Err(ENOENT),
        }
    }

    fn qid(&self, node: Node) -> Qid {
        Qid { kind: 0, version: 0, path: node as u64 }
    }

    fn stat(&self, node: Node) -> Stat {
        let mode = match node {
            Node::Root => S_IFDIR,
            Node::File => S_IFREG,
            Node::Device => S_IFCHR,
        };
        Stat::device(0, self.qid(node).path, mode | 0o700)
    }

    fn shared_extent(&mut self, node: Node, acquire: bool, writable: bool) -> Result<SharedExtent, u32> {
        assert!(matches!(node, Node::File));
        self.effects.push(Effect::SharedExtent { acquire, writable });
        Ok(SharedExtent { address: 0x4000_0000, bytes: 42 })
    }

    fn release_extent(&mut self, node: Node) -> Result<(), u32> {
        assert!(matches!(node, Node::File));
        self.effects.push(Effect::ReleaseExtent);
        Ok(())
    }

    fn write_extent(&mut self, node: Node, range: core::ops::Range<u32>) -> Result<(), u32> {
        assert!(matches!(node, Node::File));
        self.effects.push(Effect::WriteExtent(range));
        Ok(())
    }

    fn allocate(&mut self, node: Node, range: core::ops::Range<u64>) -> Result<(), u32> {
        assert!(matches!(node, Node::File));
        self.effects.push(Effect::Allocate(range));
        Ok(())
    }

    fn supports_allocation(&self, node: Node) -> bool {
        matches!(node, Node::File)
    }

    fn read_link(&mut self, _: Node, _: &mut [u8]) -> Result<usize, u32> { unreachable!() }
    fn read(&mut self, node: Node, _: u64, output: &mut [u8]) -> Result<usize, u32> {
        assert!(matches!(node, Node::File));
        output.fill(0x5a);
        Ok(output.len())
    }

    fn visit_directory(&mut self, _: Node, _: u64, _: impl FnMut(DirectoryEntry<'_>) -> bool) -> Result<(), u32> {
        unreachable!()
    }

    fn open(&mut self, _: Node, flags: u32) -> Result<(), u32> {
        if flags & (DATA_SYNC | FULL_SYNC) == 0 { Ok(()) } else { Err(EINVAL) }
    }

    fn create(&mut self, _: Node, request: Create<'_>) -> Result<Node, u32> {
        self.open(Node::File, request.flags.unwrap())?;
        Ok(Node::File)
    }

    fn write(&mut self, _: Node, offset: u64, input: &[u8]) -> Result<usize, u32> {
        if input == b"no space" {
            return Err(ENOSPC);
        }
        let count = if input == b"zero" { 0 } else { input.len() };
        self.effects.push(Effect::Write(offset, count));
        Ok(count)
    }

    fn append(&mut self, _: Node, input: &[u8]) -> Result<usize, u32> {
        self.effects.push(Effect::Append(input.len()));
        Ok(input.len())
    }

    fn sync(&mut self, _: Node, data_only: bool) -> Result<(), u32> {
        self.effects.push(Effect::Sync(data_only));
        if data_only { Ok(()) } else { Err(EIO) }
    }
}

#[test]
fn negotiation_respects_reply_capacity_on_read_and_write() {
    // The transport can admit larger requests than this endpoint can reply to.
    let mut session = Session::new(TestTree { effects: std::vec::Vec::new() }, 256);
    let mut frame = [0; 128];
    let mut response = [0; 64];
    let mut client = Client::new(&mut frame, |buffer, request| {
        let size = session.handle(&buffer[..request], &mut response).unwrap();
        buffer[..size].copy_from_slice(&response[..size]);
        Ok(size)
    });
    assert_eq!(client.negotiate(), Ok(64));
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
    let file = client.open(fid, O_RDWR).unwrap();
    assert_eq!(client.write(file, 0, &[1; 100]), Ok(41)); // Twrite has 23 header bytes.
    let mut data = [0; 100];
    assert_eq!(client.read(file, 0, &mut data), Ok(53)); // Rread has 11 header bytes.
    assert_eq!(data[..53], [0x5a; 53]);
    assert_eq!(data[53..], [0; 47]);
}

#[test]
fn allocation_requires_a_writable_regular_fid_and_valid_range() {
    let mut session = Session::new(TestTree { effects: std::vec::Vec::new() }, 256);
    let mut frame = [0; 256];
    let mut response = [0; 256];
    let mut client = Client::new(&mut frame, |buffer, input_len| {
        let len = session.handle(&buffer[..input_len], &mut response).unwrap();
        buffer[..len].copy_from_slice(&response[..len]);
        Ok(len)
    });
    client.negotiate().unwrap();
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    assert_eq!(client.supports_allocation(root), Ok(false));
    let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
    assert_eq!(client.supports_allocation(fid), Ok(true));
    let reader = client.open(fid, O_RDONLY).unwrap();
    assert_eq!(client.supports_allocation(reader.fid), Ok(true));
    assert_eq!(client.reserve_space(reader, 4096..8192), Err(EBADF));
    let Walk::Complete { fid, .. } = client.walk(root, &[b"device"]).unwrap() else { panic!("walk") };
    let device = client.open(fid, O_WRONLY).unwrap();
    assert_eq!(client.supports_allocation(device.fid), Ok(false));
    assert_eq!(client.reserve_space(device, 4096..8192), Err(crate::ENODEV));

    let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
    let writer = client.open(fid, O_WRONLY | O_APPEND).unwrap();
    assert_eq!(client.reserve_space(writer, 4..4), Err(EINVAL));
    let limit = i64::MAX as u64;
    assert_eq!(client.reserve_space(writer, limit..limit + 1), Err(crate::EFBIG));
    let start = 1 << 35;
    assert_eq!(client.reserve_space(writer, start..start + 7), Ok(()));
    assert_eq!(session.export_mut().effects.as_slice(), [Effect::Allocate(start..start + 7)]);
}

#[test]
fn page_extent_requires_an_open_readable_fid_and_local_session() {
    for local in [false, true] {
        let session = Session::new(TestTree { effects: std::vec::Vec::new() }, 256);
        let mut session = if local { session.with_local_page_grants() } else { session };
        let mut frame = [0; 256];
        let mut response = [0; 256];
        let mut client = Client::new(&mut frame, |buffer, input_len| {
            let len = session.handle(&buffer[..input_len], &mut response).unwrap();
            buffer[..len].copy_from_slice(&response[..len]);
            Ok(len)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
        let readable = client.open(fid, O_RDONLY).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
        let write_only = client.open(fid, O_WRONLY).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
        let writer = client.open(fid, O_RDWR).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"device"]).unwrap() else { panic!("walk") };
        let other = client.open(fid, O_RDWR).unwrap();
        let page = dcpu32_os_abi::vm::PAGE_SIZE;
        let range = page..3 * page;
        if local {
            let extent = SharedExtent { address: 0x4000_0000, bytes: 42 };
            assert_eq!(client.shared_extent(readable, None), Ok(extent));
            assert_eq!(client.shared_extent(readable, None), Ok(extent));
            assert_eq!(client.shared_extent(write_only, None), Err(EBADF));
            assert_eq!(client.write_extent(readable, range.clone()), Err(crate::EACCES));
            for unauthorized in [readable, write_only, other] {
                assert_eq!(client.shared_extent(readable, Some(unauthorized)), Err(crate::EACCES));
            }
            assert_eq!(client.shared_extent(readable, Some(writer)), Ok(extent));
            client.clunk(writer.fid).unwrap();
            for bad_range in [1..page, page..page, page..0, page..(page + 1)] {
                assert_eq!(client.write_extent(readable, bad_range), Err(EINVAL));
            }
            assert_eq!(client.write_extent(readable, range.clone()), Ok(()));
            assert_eq!(client.release_extent(readable), Ok(()));
            assert_eq!(client.release_extent(readable), Ok(()));
            assert_eq!(client.write_extent(readable, range.clone()), Err(crate::EACCES));
            assert_eq!(client.shared_extent(readable, None), Ok(extent));
            client.clunk(readable.fid).unwrap();
            assert_eq!(client.shared_extent(readable, None), Err(EBADF));
        } else {
            assert_eq!(client.shared_extent(readable, None), Err(super::ENOSYS));
            assert_eq!(client.release_extent(readable), Err(super::ENOSYS));
            assert_eq!(client.write_extent(readable, range.clone()), Err(super::ENOSYS));
        }
        let expected: &[Effect] = if local { &[
            Effect::SharedExtent { acquire: true, writable: false },
            Effect::SharedExtent { acquire: false, writable: false },
            Effect::SharedExtent { acquire: false, writable: true }, Effect::WriteExtent(range),
            Effect::ReleaseExtent, Effect::SharedExtent { acquire: true, writable: false },
            Effect::ReleaseExtent,
        ] } else { &[] };
        assert_eq!(session.export_mut().effects.as_slice(), expected);
    }
}

#[test]
fn write_acknowledgment_obeys_the_sync_flags_of_its_fid() {
    let mut session = Session::new(TestTree { effects: std::vec::Vec::new() }, 256);
    let mut frame = [0; 256];
    let mut response = [0; 256];
    let mut client = Client::new(&mut frame, |buffer, input_len| {
        let len = session.handle(&buffer[..input_len], &mut response).unwrap();
        buffer[..len].copy_from_slice(&response[..len]);
        Ok(len)
    });
    client.negotiate().unwrap();
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    let Walk::Complete { fid, .. } = client.walk(root, &[]).unwrap() else { panic!("clone") };
    let data = client.create(fid, b"file", O_RDWR | DATA_SYNC, 0o600, 0).unwrap();
    let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
    let full = client.open(fid, O_WRONLY | O_APPEND | FULL_SYNC | DATA_SYNC).unwrap();
    let Walk::Complete { fid, .. } = client.walk(root, &[b"file"]).unwrap() else { panic!("walk") };
    let plain = client.open(fid, O_WRONLY).unwrap();
    let Walk::Complete { fid, .. } = client.walk(root, &[b"device"]).unwrap() else { panic!("walk") };
    assert_eq!(client.open(fid, O_WRONLY | FULL_SYNC), Err(EOPNOTSUPP));
    assert!(client.open(fid, O_RDONLY).is_ok());

    assert_eq!(client.write(data, 0, b"delta"), Ok(5));
    assert_eq!(client.write(data, 5, b"zero"), Ok(0));
    assert_eq!(client.write(data, 5, b"no space"), Err(ENOSPC));
    assert_eq!(client.write(full, 200, b"append"), Err(EIO));
    assert_eq!(client.write(plain, 1, b"x"), Ok(1));
    assert_eq!(session.tree.effects, [
        Effect::Write(0, 5), Effect::Sync(true), Effect::Write(5, 0),
        Effect::Append(6), Effect::Sync(false), Effect::Write(1, 1),
    ]);
}
