//! Build the cold RAM image consumed directly by the DCPU-32 emulator.
use dcpu32_adapters::{
    assembler,
    board::{Board, DISK, UART},
    elf::{Image, Layout, LoadOptions},
    user::PROGRAM_BASE,
};
use dcpu32_application::boot::{populate, BootMemory, Region};
use dcpu32_os_abi::vm;
use dcpu32_os_abi::{
    BootTask, ARCHIVE_SLOT, BOOT_ARCHIVE, BOOT_FREE_RAM, BOOT_SERVICES, BOOT_TASKS,
    BOOT_TASK_COUNT, MAX_BOOT_TASKS, SERVER_SLOT,
};
use std::{env, fs, process::ExitCode};

const MIN_RAM: u32 = 16 << 20;
const PAGE: u32 = vm::PAGE_SIZE;
const USER_STACK: u32 = 0x8000_0000;

fn layout<'a>(file: &'a [u8]) -> Result<Layout<'a>, String> {
    let mut options = LoadOptions::new(USER_STACK);
    options.reserved = vec![
        0..u64::from(PAGE), u64::from(vm::START)..u64::from(vm::END), 0xffff_0000..1u64 << 32,
    ];
    Image::parse(file)
        .and_then(|image| image.validate(&options))
        .map_err(|err| err.to_string())
}

#[cfg(test)]
fn build(kernel: &[u8], client: &[u8], server: &[u8]) -> Result<Vec<u8>, String> {
    build_with_clients(kernel, client, server, None, &[])
}

fn build_with_clients(
    kernel: &[u8],
    client: &[u8],
    server: &[u8],
    archive: Option<&[u8]>,
    extra_clients: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    let count = extra_clients.len() + 2 + usize::from(archive.is_some());
    if count > MAX_BOOT_TASKS {
        return Err(format!("image supports at most {MAX_BOOT_TASKS} boot tasks"));
    }
    let kernel = layout(kernel).map_err(|e| format!("kernel: {e}"))?;
    let client = layout(client).map_err(|e| format!("client: {e}"))?;
    let server = layout(server).map_err(|e| format!("server: {e}"))?;
    let isolated_archive = archive.is_some();
    let mut high_water = PROGRAM_BASE;
    for segment in kernel.segments() {
        // The reset trampoline, descriptors and kernel trap stack live below
        // PROGRAM_BASE. Physical kernel segments must fit entirely above them.
        let end = segment
            .va
            .checked_add(segment.mem_len)
            .ok_or("kernel segment overflow")?;
        if segment.va < PROGRAM_BASE || end > MIN_RAM {
            return Err("kernel segment outside physical kernel window".into());
        }
        high_water = high_water.max(end);
    }

    // The assembler takes numeric JMP operands as signed word displacements.
    let jump = assembler::assemble(&format!("JMP {}", (kernel.entry() - 4) / 4))?;
    let mut board = Board::new(MIN_RAM as usize, &jump)?;
    for segment in kernel.segments() {
        board.load_ram(segment.va, segment.file)?;
    }

    let mut free = high_water.next_multiple_of(PAGE);
    let extra = extra_clients.iter().map(|file| layout(file));
    for (slot, process) in [Ok(client), Ok(server)]
        .into_iter()
        .chain(archive.map(layout))
        .chain(extra)
        .enumerate()
    {
        let process = process.map_err(|error| format!("task {}: {error}", slot + 1))?;
        let devices: &[_] = match (slot, isolated_archive) {
            (SERVER_SLOT, false) => &[UART, DISK],
            (SERVER_SLOT, true) => &[UART],
            (ARCHIVE_SLOT, true) => &[DISK],
            _ => &[],
        };
        let code = process.segments().iter().map(|s| Region {
            address: s.va,
            size: s.mem_len,
            data: s.file,
            rights: u32::from(s.page_flags()),
        });
        let stack = Region {
            address: process.stack_bottom(),
            size: process.stack_top() - process.stack_bottom(),
            data: &[],
            rights: 6,
        };
        let (root, next) = populate(&mut board, free, code.chain([stack]), devices)?;
        let descriptor = BOOT_TASKS + (core::mem::size_of::<BootTask>() * slot) as u32;
        let task: BootTask = [root, process.entry(), process.stack_top()];
        for (i, word) in task.into_iter().enumerate() {
            board.load_ram(descriptor + 4 * i as u32, &word.to_le_bytes())?;
        }
        free = next;
    }
    board.load_ram(BOOT_TASK_COUNT, &(count as u32).to_le_bytes())?;
    board.load_ram(BOOT_FREE_RAM, &free.to_le_bytes())?;
    let services = if isolated_archive { BOOT_ARCHIVE } else { 0 };
    board.load_ram(BOOT_SERVICES, &services.to_le_bytes())?;
    let mut image = board.into_ram();
    image.truncate(free as usize);
    Ok(image)
}

fn run() -> Result<(), String> {
    let paths: Vec<_> = env::args_os().skip(1).collect();
    let [kernel, client, server, output, additional @ ..] = paths.as_slice() else {
        return Err("usage: os-image KERNEL.elf CLIENT.elf SERVER.elf OUTPUT.bin [--archive ARCHIVE.elf] [CLIENT.elf ...]".into());
    };
    let read = |path| fs::read(path).map_err(|e| format!("{path:?}: {e}"));
    let (archive, additional) = match additional {
        [flag, archive, clients @ ..] if flag == "--archive" => (Some(read(archive)?), clients),
        [flag] if flag == "--archive" => return Err("--archive requires an ELF path".into()),
        clients => (None, clients),
    };
    if additional.len() + 2 + usize::from(archive.is_some()) > MAX_BOOT_TASKS {
        return Err(format!("image supports at most {MAX_BOOT_TASKS} boot tasks"));
    }
    let additional = additional.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let image = build_with_clients(&read(kernel)?, &read(client)?, &read(server)?, archive.as_deref(), &additional)?;
    fs::write(output, image).map_err(|e| format!("{output:?}: {e}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("os-image: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_adapters::elf::{executable, Segment};

    fn example(base: u32, file: &[u8], mem_len: u32) -> Vec<u8> {
        executable(
            base,
            &[Segment {
                va: base,
                file,
                mem_len,
                elf_flags: 5,
            }],
        )
        .unwrap()
    }

    fn word(image: &[u8], address: u32) -> u32 {
        u32::from_le_bytes(
            image[address as usize..address as usize + 4]
                .try_into()
                .unwrap(),
        )
    }

    fn pte(image: &[u8], root: u32, va: u32) -> u32 {
        let directory = word(image, root + (va >> 22) * 4);
        if directory & 1 == 0 {
            return 0;
        }
        word(image, (directory & !0xfff) + ((va >> 12) & 1023) * 4)
    }

    #[test]
    fn private_images_and_stacks_with_server_mmio_only() {
        let kernel = example(PROGRAM_BASE, b"boot", PAGE);
        let client = example(PROGRAM_BASE, b"user", PAGE * 2);
        let server = example(PROGRAM_BASE, b"uart", PAGE);
        let image = build_with_clients(&kernel, &client, &server, None, &[client.clone()]).unwrap();
        assert!(image.len() < MIN_RAM as usize);
        assert_eq!(word(&image, BOOT_FREE_RAM) as usize, image.len());
        assert_eq!(word(&image, BOOT_FREE_RAM) % PAGE, 0);
        assert_eq!(
            &image[PROGRAM_BASE as usize..PROGRAM_BASE as usize + 4],
            b"boot"
        );
        let client_root = word(&image, BOOT_TASKS);
        let server_root = word(&image, BOOT_TASKS + 12);
        let second_client = word(&image, BOOT_TASKS + 24);
        assert_eq!(word(&image, BOOT_TASK_COUNT), 3);
        assert_ne!(client_root, server_root);
        assert_ne!(client_root, second_client);
        let private = |address, root, rights, expected: &[u8]| {
            let page = pte(&image, root, address);
            assert_eq!(page & 0xfff, rights);
            let frame = (page & !0xfff) as usize;
            assert!(frame >= PROGRAM_BASE as usize + PAGE as usize);
            assert_eq!(&image[frame..frame + expected.len()], expected);
            frame
        };
        private(PROGRAM_BASE, client_root, 0x1b, b"user");
        private(PROGRAM_BASE, server_root, 0x1b, b"uart");
        private(PROGRAM_BASE + PAGE, client_root, 0x1b, &[0; 64]);
        let stack1 = private(USER_STACK - PAGE, client_root, 0x17, &[0; 8]);
        let stack2 = private(USER_STACK - PAGE, server_root, 0x17, &[0; 8]);
        assert_ne!(stack1, stack2);
        assert_eq!(pte(&image, client_root, UART), 0);
        assert_eq!(pte(&image, second_client, UART), 0);
        assert_eq!(pte(&image, server_root, UART), UART | 0x17);
        assert_eq!(pte(&image, client_root, DISK), 0);
        assert_eq!(pte(&image, second_client, DISK), 0);
        assert_eq!(pte(&image, server_root, DISK), DISK | 0x17);
        for (slot, root) in [(0, client_root), (12, server_root), (24, second_client)] {
            assert_eq!(word(&image, BOOT_TASKS + slot + 4), PROGRAM_BASE);
            assert_eq!(word(&image, BOOT_TASKS + slot + 8), USER_STACK);
            assert_eq!(pte(&image, root, BOOT_TASKS), 0);
            assert_eq!(pte(&image, root, 0x300000), 0);
        }
    }

    #[test]
    fn archive_profile_moves_disk_to_its_service_task() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        let image = build_with_clients(&elf, &elf, &elf, Some(&elf), &[elf.clone()]).unwrap();
        assert_eq!(word(&image, BOOT_SERVICES), BOOT_ARCHIVE);
        assert_eq!(word(&image, BOOT_TASK_COUNT), 4);
        for (slot, devices) in [(0, (0, 0)), (1, (UART | 0x17, 0)), (2, (0, DISK | 0x17)), (3, (0, 0))] {
            let root = word(&image, BOOT_TASKS + 12 * slot);
            assert_eq!((pte(&image, root, UART), pte(&image, root, DISK)), devices);
        }
    }

    #[test]
    fn invalid_layout_is_rejected_before_output() {
        let valid = example(PROGRAM_BASE, b"test", PAGE);
        let too_low = example(0x300000, b"test", PAGE);
        let io_collision = example(UART, b"test", PAGE);
        let stack_collision = example(USER_STACK - PAGE, b"test", PAGE);
        let vm_collision = example(vm::START, b"test", PAGE);
        let too_large = example(PROGRAM_BASE, b"test", MIN_RAM);
        assert!(build(&too_low, &valid, &valid).is_err());
        assert!(build(&valid, &valid, &io_collision).is_err());
        assert!(build(&valid, &stack_collision, &valid).is_err());
        assert!(build(&valid, &vm_collision, &valid).is_err());
        assert!(build(&too_large, &valid, &valid).is_err());
        assert!(build(&valid, &too_large, &valid).is_err());
    }
}
