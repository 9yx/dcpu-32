//! The framebuffer export, independent of MMIO and kernel transport.

use super::{devices::DeviceNode, font_session::FontSession, DirectoryEntry, Qid, StandardDevices, Tree};
use crate::{
    dirent::DT_CHR,
    stat::{Stat, S_IFCHR},
    EACCES, EBADF, EBUSY, EINVAL, EISDIR, ENOENT, ENOTDIR, EOVERFLOW, O_RDONLY, O_WRONLY,
};

pub const HGC_WIDTH: usize = 720;
pub const HGC_HEIGHT: usize = 348;
pub const HGC_STRIDE: usize = HGC_WIDTH / 8;
pub const HGC_FRAME_BYTES: usize = HGC_STRIDE * HGC_HEIGHT;
pub const LPT1_PATH: &[u8] = b"/dev/lpt1";

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum HgcControl {
    Blank = 0,
    Unblank = 1,
    Text = 2,
    Graphics = 3,
}

/// A complete, row-major 1-bit framebuffer becomes visible on present.
pub trait FrameSink {
    fn stage(&mut self, offset: usize, bytes: &[u8]);
    fn present(&mut self);
    fn set_output_enabled(&mut self, enabled: bool);
    fn graphics_mode(&self) -> bool;
    fn set_graphics_mode(&mut self, graphics: bool);
}

pub struct GraphicsExport<'a, D> {
    display: D,
    // The single writer owns this stream offset until its fid is clunked.
    writer: Option<u64>,
    fonts: Option<FontSession<'a>>,
    parallel: Option<ParallelPort>,
}

struct ParallelPort {
    send: fn(&[u8]) -> Result<usize, u32>,
    open: bool,
}

impl<'a, D: FrameSink> GraphicsExport<'a, D> {
    pub const fn new(display: D) -> Self {
        Self {
            display,
            writer: None,
            fonts: None,
            parallel: None,
        }
    }

    pub fn with_fonts(mut self, storage: &'a mut [u8]) -> Self {
        self.fonts = Some(FontSession::new(storage));
        self
    }

    pub fn with_parallel_port(mut self, send: fn(&[u8]) -> Result<usize, u32>) -> Self {
        self.parallel = Some(ParallelPort { send, open: false });
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GraphicsNode {
    Root,
    Null,
    Tty,
    Hgc,
    Control,
    FontCatalog,
    FontControl,
    Printer,
}

impl<D: FrameSink> Tree for GraphicsExport<'_, D> {
    type Node = GraphicsNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        StandardDevices.attach(user, uid, export)?;
        Ok(GraphicsNode::Root)
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        if parent != GraphicsNode::Root {
            return Err(ENOTDIR);
        }
        match name {
            b"null" => Ok(GraphicsNode::Null),
            b"tty" => Ok(GraphicsNode::Tty),
            b"hgc" => Ok(GraphicsNode::Hgc),
            b"hgcctl" => Ok(GraphicsNode::Control),
            b"gdifonts" if self.fonts.is_some() => Ok(GraphicsNode::FontCatalog),
            b"gdifontctl" if self.fonts.is_some() => Ok(GraphicsNode::FontControl),
            b"lpt1" if self.parallel.is_some() => Ok(GraphicsNode::Printer),
            b".." => Ok(GraphicsNode::Root),
            _ => Err(ENOENT),
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        let (kind, path) = match node {
            GraphicsNode::Root => return DeviceNode::Root.qid(),
            GraphicsNode::Null => return DeviceNode::Null.qid(),
            GraphicsNode::Tty => return DeviceNode::Tty.qid(),
            GraphicsNode::Hgc => (0, 2),
            GraphicsNode::Control => (0, 3),
            GraphicsNode::FontCatalog => (0, 4),
            GraphicsNode::FontControl => (0, 5),
            GraphicsNode::Printer => (0, 6),
        };
        Qid {
            kind,
            version: 0,
            path,
        }
    }

    fn stat(&self, node: Self::Node) -> Stat {
        let mode = match node {
            GraphicsNode::Root => return DeviceNode::Root.stat(),
            GraphicsNode::Null => return DeviceNode::Null.stat(),
            GraphicsNode::Tty => return DeviceNode::Tty.stat(),
            GraphicsNode::Hgc | GraphicsNode::Control => S_IFCHR | 0o200,
            GraphicsNode::FontCatalog => S_IFCHR | 0o444,
            GraphicsNode::FontControl | GraphicsNode::Printer => S_IFCHR | 0o222,
        };
        Stat::device(0, self.qid(node).path, mode)
    }

    fn read_link(&mut self, _node: Self::Node, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        match node {
            GraphicsNode::Root => DeviceNode::Root.open(flags),
            GraphicsNode::Null => DeviceNode::Null.open(flags),
            GraphicsNode::Tty => DeviceNode::Tty.open(flags),
            GraphicsNode::Control if flags == O_WRONLY => Ok(()),
            GraphicsNode::Control => Err(EACCES),
            GraphicsNode::FontCatalog if flags == O_RDONLY => {
                self.fonts.as_mut().ok_or(ENOENT)?.open_reader()
            }
            GraphicsNode::FontControl if flags == O_WRONLY => {
                self.fonts.as_mut().ok_or(ENOENT)?.open_writer()
            }
            GraphicsNode::Printer if flags == O_WRONLY => {
                let port = self.parallel.as_mut().ok_or(ENOENT)?;
                if port.open {
                    return Err(EBUSY);
                }
                port.open = true;
                Ok(())
            }
            GraphicsNode::FontCatalog | GraphicsNode::FontControl | GraphicsNode::Printer => {
                Err(EACCES)
            }
            GraphicsNode::Hgc if flags != O_WRONLY => Err(EACCES),
            GraphicsNode::Hgc if self.writer.is_some() || !self.display.graphics_mode() => {
                Err(EBUSY)
            }
            GraphicsNode::Hgc => {
                self.writer = Some(0);
                Ok(())
            }
        }
    }

    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::FontCatalog => {
                Ok(self.fonts.as_ref().ok_or(ENOENT)?.read(offset, output))
            }
            GraphicsNode::Root => Err(EISDIR),
            GraphicsNode::Null => StandardDevices.read(DeviceNode::Null, offset, output),
            GraphicsNode::Tty => StandardDevices.read(DeviceNode::Tty, offset, output),
            _ => Err(EBADF),
        }
    }

    fn write(&mut self, node: Self::Node, offset: u64, bytes: &[u8]) -> Result<usize, u32> {
        if node == GraphicsNode::Null {
            return StandardDevices.write(DeviceNode::Null, offset, bytes);
        }
        if node == GraphicsNode::Tty {
            return StandardDevices.write(DeviceNode::Tty, offset, bytes);
        }
        if node == GraphicsNode::Printer {
            let port = self
                .parallel
                .as_ref()
                .filter(|port| port.open)
                .ok_or(EBADF)?;
            return (port.send)(bytes);
        }
        if node == GraphicsNode::FontControl {
            return self.fonts.as_mut().ok_or(ENOENT)?.write(offset, bytes);
        }
        if node == GraphicsNode::Control {
            match *bytes {
                [] => return Ok(0),
                [command] if command == HgcControl::Blank as u8 => {
                    self.display.set_output_enabled(false);
                }
                [command] if command == HgcControl::Unblank as u8 => {
                    self.display.set_output_enabled(true);
                }
                [command]
                    if command == HgcControl::Text as u8
                        || command == HgcControl::Graphics as u8 =>
                {
                    if self.writer.is_some() {
                        return Err(EBUSY);
                    }
                    self.display
                        .set_graphics_mode(command == HgcControl::Graphics as u8);
                }
                _ => return Err(EINVAL),
            }
            return Ok(1);
        }
        if node != GraphicsNode::Hgc || self.writer.is_none() {
            return Err(EBADF);
        }
        if self.writer != Some(offset) {
            return Err(EINVAL);
        }
        let position = (offset % HGC_FRAME_BYTES as u64) as usize;
        let count = bytes.len().min(HGC_FRAME_BYTES - position);
        let next = offset.checked_add(count as u64).ok_or(EOVERFLOW)?;
        self.display.stage(position, &bytes[..count]);
        if position + count == HGC_FRAME_BYTES {
            self.display.present();
        }
        self.writer = Some(next);
        Ok(count)
    }

    fn append(&mut self, node: Self::Node, input: &[u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::Null => StandardDevices.append(DeviceNode::Null, input),
            GraphicsNode::Tty => StandardDevices.append(DeviceNode::Tty, input),
            _ => Err(crate::EROFS),
        }
    }

    fn close(&mut self, node: Self::Node) {
        match node {
            GraphicsNode::Hgc => self.writer = None,
            GraphicsNode::FontCatalog => self.fonts.as_mut().unwrap().close_reader(),
            GraphicsNode::FontControl => self.fonts.as_mut().unwrap().close_writer(),
            GraphicsNode::Printer => self.parallel.as_mut().unwrap().open = false,
            _ => (),
        }
    }

    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        if node != GraphicsNode::Root {
            return Err(ENOTDIR);
        }
        let entries: [Option<(GraphicsNode, &[u8])>; 7] = [
            Some((GraphicsNode::Hgc, b"hgc")),
            Some((GraphicsNode::Control, b"hgcctl")),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontCatalog, b"gdifonts".as_slice())),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontControl, b"gdifontctl".as_slice())),
            self.parallel
                .as_ref()
                .map(|_| (GraphicsNode::Printer, b"lpt1".as_slice())),
            Some((GraphicsNode::Null, b"null")),
            Some((GraphicsNode::Tty, b"tty")),
        ];
        for (index, (node, name)) in entries
            .into_iter()
            .flatten()
            .enumerate()
            .skip(offset.min(entries.len() as u64) as usize)
        {
            if !visit(DirectoryEntry {
                qid: self.qid(node),
                next: index as u64 + 1,
                kind: DT_CHR,
                name,
            }) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::EPERM;
    use super::*;
    use crate::ninep::{Client, Fid, Session, Walk};
    use core::cell::Cell;

    struct Probe<'a> {
        visible: &'a Cell<(u8, u8)>,
        enabled: &'a Cell<bool>,
        graphics: bool,
        staging: [u8; HGC_FRAME_BYTES],
    }

    impl FrameSink for Probe<'_> {
        fn stage(&mut self, offset: usize, bytes: &[u8]) {
            self.staging[offset..offset + bytes.len()].copy_from_slice(bytes);
        }

        fn present(&mut self) {
            self.visible
                .set((self.staging[0], self.staging[HGC_FRAME_BYTES - 1]));
        }

        fn set_output_enabled(&mut self, enabled: bool) {
            self.enabled.set(enabled);
        }

        fn graphics_mode(&self) -> bool {
            self.graphics
        }

        fn set_graphics_mode(&mut self, graphics: bool) {
            self.graphics = graphics;
            self.enabled.set(true);
        }
    }

    fn walk(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>,
        root: Fid,
    ) -> Fid {
        match client.walk(root, &[b"hgc"]).unwrap() {
            Walk::Complete { fid, .. } => fid,
            other => panic!("unexpected walk result {other:?}"),
        }
    }

    #[test]
    fn write_publishes_only_complete_frames_and_clunk_releases_writer() {
        const MSIZE: usize = 512;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let invalid_count = Cell::new(false);
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        });
        let mut server = Session::new(export, MSIZE as u32);
        let mut storage = [0; MSIZE];
        let mut client = Client::new(&mut storage, |buffer: &mut [u8], input_len| {
            let mut input = [0; MSIZE];
            input[..input_len].copy_from_slice(&buffer[..input_len]);
            if invalid_count.replace(false) {
                assert_eq!(input[4], super::super::wire::TWRITE);
                input[19..23].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            server
                .handle(&input[..input_len], buffer)
                .map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        assert_eq!(client.attach(1, b"root", b""), Err(EPERM));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid: null, .. } = client.walk(root, &[b"null"]).unwrap() else {
            panic!("missing null device")
        };
        let null_open = client.open(null, crate::O_RDWR | crate::O_APPEND).unwrap();
        assert_eq!(client.write(null_open, 100, b"discard"), Ok(7));
        assert_eq!(client.read(null_open, 100, &mut [0]), Ok(0));
        client.clunk(null).unwrap();
        let Walk::Complete { fid: control, .. } = client.walk(root, &[b"hgcctl"]).unwrap() else {
            panic!("missing display control")
        };
        assert_eq!(client.open(control, O_RDONLY), Err(EACCES));
        let control_open = client.open(control, O_WRONLY).unwrap();
        assert_eq!(client.write(control_open, 0, &[0, 1]), Err(EINVAL));
        assert!(enabled.get());
        assert_eq!(client.write(control_open, 0, &[0]), Ok(1));
        assert!(!enabled.get());
        assert_eq!(client.write(control_open, 1, &[1]), Ok(1));
        assert!(enabled.get());
        let fid = walk(&mut client, root);
        assert_eq!(client.open(fid, O_RDONLY), Err(EACCES));
        assert_eq!(
            client.write(control_open, 2, &[HgcControl::Text as u8]),
            Ok(1)
        );
        assert_eq!(client.open(fid, O_WRONLY), Err(EBUSY));
        assert_eq!(
            client.write(control_open, 3, &[HgcControl::Graphics as u8]),
            Ok(1)
        );
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(
            client.write(control_open, 4, &[HgcControl::Text as u8]),
            Err(EBUSY)
        );
        assert_eq!(
            client.write(control_open, 4, &[HgcControl::Graphics as u8]),
            Err(EBUSY)
        );
        client.clunk(control).unwrap();
        let second = walk(&mut client, root);
        assert_eq!(client.open(second, O_WRONLY), Err(EBUSY));
        assert_eq!(client.read(writer, 0, &mut [0]), Err(EBADF));
        assert_eq!(client.write(writer, 1, &[4]), Err(EINVAL));

        invalid_count.set(true);
        assert_eq!(client.write(writer, 0, &[9]), Err(EINVAL));
        let data = [0x81; MSIZE];
        let mut offset = 0;
        while offset < HGC_FRAME_BYTES - 1 {
            let remaining = HGC_FRAME_BYTES - 1 - offset;
            offset += client
                .write(writer, offset as u64, &data[..remaining.min(MSIZE)])
                .unwrap();
        }
        assert_eq!(visible.get(), (0, 0));
        // This write would straddle frames. Only the final byte is consumed.
        assert_eq!(client.write(writer, offset as u64, &[0x25, 0x42]), Ok(1));
        assert_eq!(visible.get(), (0x81, 0x25));
        assert_eq!(client.write(writer, HGC_FRAME_BYTES as u64, &[0x42]), Ok(1));
        assert_eq!(visible.get(), (0x81, 0x25));
        client.clunk(fid).unwrap();
        assert_eq!(client.write(writer, 0, &[1]), Err(EBADF));

        let writer = client.open(second, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &[0x92]), Ok(1));
        // A new protocol version also clunks all open fids.
        client.negotiate().unwrap();
        assert_eq!(visible.get(), (0x81, 0x25));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let last = walk(&mut client, root);
        let writer = client.open(last, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &[0x21]), Ok(1));
    }
}
