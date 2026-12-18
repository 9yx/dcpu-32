//! Build the cold RAM image consumed directly by the DCPU-32 emulator.
use dcpu32_adapters::{
    assembler,
    board::{Board, DISK, ENTROPY, ETHERNET, HGC_REGS, HGC_VRAM, SPEAKER, UART},
    elf::{Image, Layout, LoadOptions},
    hgc::VRAM_SIZE,
    user::PROGRAM_BASE,
};
use dcpu32_application::boot::{populate, BootMemory, DevicePage, Region};
use dcpu32_os_abi::vm;
use dcpu32_os_abi::process::{command_name, BOOT_NAMES, NAME_BYTES};
use dcpu32_os_abi::{
    BootTask, ARCHIVE_SLOT, ARG_MAX, BOOT_ARCHIVE, BOOT_CLIENT_START, BOOT_FREE_RAM, BOOT_GRAPHICS, BOOT_SERVICES,
    BOOT_NETWORK, BOOT_TASKS, BOOT_TASK_COUNT, GRAPHICS_SLOT, MAX_BOOT_TASKS, SERVER_SLOT,
    BOOT_ARCHIVE_CONFIG, boot_mount_member, exec_argument_bytes,
};
use std::{env, fs, path::Path, process::ExitCode};

const MIN_RAM: u32 = 16 << 20;
// Both POSIX test profiles run with 32 MiB.
const POSIX_RAM: u32 = 32 << 20;
// The emulator and Hercules checks use GRAPHICS_RAM_MIB in os/arch/dcpu32/build.mk.
const GRAPHICS_RAM: u32 = 40 << 20;
const PAGE: u32 = vm::PAGE_SIZE;
const USER_STACK: u32 = 0x8000_0000;
// The archive service constructs the tmpfs and its 9P session on the stack.
const ARCHIVE_STACK_BYTES: u32 = 1024 * 1024;
// Private smoltcp stack construction also needs more than an application stack.
const NETWORK_STACK_BYTES: u32 = 128 * 1024;

fn layout(file: &[u8]) -> Result<Layout<'_>, String> {
    layout_with_options(file, LoadOptions::new(USER_STACK))
}

fn layout_with_options(file: &[u8], mut options: LoadOptions) -> Result<Layout<'_>, String> {
    options.reserved = vec![
        0..u64::from(PAGE), u64::from(vm::START)..u64::from(vm::END), 0xffff_0000..1u64 << 32,
    ];
    Image::parse(file)
        .and_then(|image| image.validate(&options))
        .map_err(|err| err.to_string())
}

#[cfg(test)]
fn build(kernel: &[u8], client: &[u8], server: &[u8]) -> Result<Vec<u8>, String> {
    build_with_clients(kernel, client, server, None, None, &[], b"/", None, None)
}

struct Launch<'a> {
    argv: &'a [&'a [u8]],
    envp: &'a [&'a [u8]],
}

struct BootNetwork<'a> {
    image: &'a [u8],
    service: bool,
}

fn build_with_clients(
    kernel: &[u8],
    client: &[u8],
    server: &[u8],
    archive: Option<&[u8]>,
    graphics: Option<&[u8]>,
    extra_clients: &[Vec<u8>],
    mount_at: &[u8],
    launch: Option<Launch<'_>>,
    network: Option<BootNetwork<'_>>,
) -> Result<Vec<u8>, String> {
    if boot_mount_member(mount_at).is_none() || (mount_at != b"/" && archive.is_none()) {
        return Err("mount path must be absolute, canonical, outside /tmp, /dev and /proc, and backed by --archive".into());
    }
    if graphics.is_some() && archive.is_none() {
        return Err("graphics profile requires the 9P archive profile".into());
    }
    let network_slot = 2 + usize::from(archive.is_some()) + usize::from(graphics.is_some());
    let count = network_slot + usize::from(network.is_some()) + extra_clients.len();
    if count > MAX_BOOT_TASKS {
        return Err(format!("image supports at most {MAX_BOOT_TASKS} boot tasks"));
    }
    let kernel = layout(kernel).map_err(|e| format!("kernel: {e}"))?;
    let client = layout(client).map_err(|e| format!("client: {e}"))?;
    let server = layout(server).map_err(|e| format!("server: {e}"))?;
    let start = if let Some(Launch { argv, envp }) = launch.as_ref() {
        let text = argv.iter().chain(envp.iter()).map(|string| string.len() + 1).sum();
        if exec_argument_bytes(text, argv.len() + envp.len()) > ARG_MAX {
            return Err(format!("client arguments and environment exceed {ARG_MAX} bytes"));
        }
        Some(client.start_block(argv, envp).map_err(|e| format!("client: {e}"))?)
    } else {
        None
    };
    let isolated_archive = archive.is_some();
    let isolated_graphics = graphics.is_some();
    let mut graphics_pages = vec![DevicePage::read_write(vm::GPU_MMIO), DevicePage::read_write(vm::INPUT_MMIO), DevicePage::read_write(vm::SND_MMIO), DevicePage::read_write(HGC_REGS), DevicePage::read_write(SPEAKER), DevicePage::read_only(ENTROPY)];
    graphics_pages.extend((HGC_VRAM..HGC_VRAM + VRAM_SIZE as u32).step_by(PAGE as usize).map(DevicePage::read_write));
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
    let ram = if isolated_graphics {
        GRAPHICS_RAM
    } else {
        POSIX_RAM
    };
    let mut board = Board::new(ram as usize, &jump)?;
    for segment in kernel.segments() {
        board.load_ram(segment.va, segment.file)?;
    }

    let mut free = high_water.next_multiple_of(PAGE);
    let extra = extra_clients.iter().map(|file| layout(file));
    for (slot, process) in [Ok(client), Ok(server)]
        .into_iter()
        .chain(archive.map(|file| {
            let mut options = LoadOptions::new(USER_STACK);
            options.stack_size = ARCHIVE_STACK_BYTES;
            layout_with_options(file, options)
        }))
        .chain(graphics.map(layout))
        .chain(network.as_ref().map(|driver| {
            let mut options = LoadOptions::new(USER_STACK);
            if driver.service { options.stack_size = NETWORK_STACK_BYTES; }
            layout_with_options(driver.image, options)
        }))
        .chain(extra)
        .enumerate()
    {
        let process = process.map_err(|error| format!("task {}: {error}", slot + 1))?;
        let devices: &[_] = match slot {
            SERVER_SLOT if isolated_archive => &[DevicePage::read_write(UART), DevicePage::read_only(ENTROPY)],
            SERVER_SLOT => &[DevicePage::read_write(UART), DevicePage::read_write(DISK), DevicePage::read_write(vm::BLK_MMIO), DevicePage::read_only(ENTROPY)],
            ARCHIVE_SLOT if isolated_archive => &[DevicePage::read_write(DISK), DevicePage::read_write(vm::BLK_MMIO), DevicePage::read_write(vm::P9_MMIO)],
            GRAPHICS_SLOT if isolated_graphics => &graphics_pages,
            slot if slot == network_slot => match network.as_ref() {
                Some(BootNetwork { service: true, .. }) =>
                    &[DevicePage::read_write(ETHERNET), DevicePage::read_write(vm::NET_MMIO), DevicePage::read_only(ENTROPY)],
                Some(_) => &[DevicePage::read_write(ETHERNET)],
                None => &[],
            },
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
        let config = (slot == ARCHIVE_SLOT && isolated_archive).then_some(Region {
            address: BOOT_ARCHIVE_CONFIG,
            size: PAGE,
            data: mount_at,
            rights: 2,
        });
        if config.is_some() && process.segments().iter().any(|segment| {
            segment.va < BOOT_ARCHIVE_CONFIG + PAGE
                && u64::from(segment.va) + u64::from(segment.mem_len) > u64::from(BOOT_ARCHIVE_CONFIG)
        }) {
            return Err("archive ELF overlaps its mount configuration page".into());
        }
        let arguments = start.as_ref().filter(|_| slot == 0).map(|block| Region {
            address: block.block_va,
            size: block.bytes.len() as u32,
            data: &block.bytes,
            rights: 6,
        });
        let regions = code.chain([stack]).chain(config).chain(arguments);
        let (root, next) = populate(&mut board, free, regions, devices)?;
        let descriptor = BOOT_TASKS + (core::mem::size_of::<BootTask>() * slot) as u32;
        let task: BootTask = [root, process.entry(), process.stack_top()];
        let mut bounds = dcpu32_os_abi::process::ImageBounds::EMPTY;
        let mut hash = dcpu32_os_abi::profile::ImageHash::new();
        for segment in process.segments() {
            if segment.elf_flags & 1 != 0 && segment.mem_len != 0 {
                hash.segment(segment.va, segment.file.len() as u32);
                hash.update(segment.file);
            }
            bounds.include(segment.va, segment.va + segment.file.len() as u32, segment.elf_flags & 1 != 0);
        }
        let at = dcpu32_os_abi::BOOT_IMAGE_HASHES + slot as u32 * 8;
        board.load_ram(at, hash.finish().map(u32::to_le_bytes).as_flattened())?;
        let base = dcpu32_os_abi::BOOT_IMAGE_BOUNDS + slot as u32 * 16;
        for (i, value) in [bounds.code_start, bounds.code_end, bounds.data_start, bounds.data_end].into_iter().enumerate() {
            board.load_ram(base + i as u32 * 4, &value.to_le_bytes())?;
        }
        for (i, word) in task.into_iter().enumerate() {
            board.load_ram(descriptor + 4 * i as u32, &word.to_le_bytes())?;
        }
        free = next;
    }
    board.load_ram(BOOT_TASK_COUNT, &(count as u32).to_le_bytes())?;
    board.load_ram(BOOT_FREE_RAM, &free.to_le_bytes())?;
    if let Some(start) = start {
        board.load_ram(BOOT_CLIENT_START, &start.block_va.to_le_bytes())?;
        if let Some(launch) = launch {
            let base = dcpu32_os_abi::BOOT_CLIENT_ARGV;
            let text = start.block_va + 16 + 4 * (launch.argv.len() + launch.envp.len() + 2) as u32;
            board.load_ram(base, &text.to_le_bytes())?;
            let length: usize = launch.argv.iter().map(|arg| arg.len() + 1).sum();
            board.load_ram(base + 4, &(length as u32).to_le_bytes())?;
            let env_bytes: usize = launch.envp.iter().map(|arg| arg.len() + 1).sum();
            board.load_ram(dcpu32_os_abi::BOOT_CLIENT_ENV_BYTES, &(env_bytes as u32).to_le_bytes())?;
        }
    }
    let services = u32::from(isolated_archive) * BOOT_ARCHIVE
        | u32::from(isolated_graphics) * BOOT_GRAPHICS
        | u32::from(network.is_some_and(|driver| driver.service)) * BOOT_NETWORK;
    board.load_ram(BOOT_SERVICES, &services.to_le_bytes())?;
    let mut image = board.into_ram();
    image.truncate(free as usize);
    Ok(image)
}

fn run() -> Result<(), String> {
    let paths: Vec<_> = env::args_os().skip(1).collect();
    let [kernel, client, server, output, additional @ ..] = paths.as_slice() else {
        return Err("usage: os-image KERNEL.elf CLIENT.elf SERVER.elf OUTPUT.bin [--archive ARCHIVE.elf [--mount-at /DIRECTORY] [--graphics HGC.elf]] [--network DRIVER.elf | --network-service SERVER.elf] [--arg VALUE | --env NAME=VALUE]... [CLIENT.elf ...]".into());
    };
    let mut commands = vec![client, server];
    let read = |path| fs::read(path).map_err(|e| format!("{path:?}: {e}"));
    let (archive, additional) = match additional {
        [flag, archive, clients @ ..] if flag == "--archive" => {
            commands.push(archive);
            (Some(read(archive)?), clients)
        }
        [flag] if flag == "--archive" => return Err("--archive requires an ELF path".into()),
        clients => (None, clients),
    };
    let (mount_at, additional) = match additional {
        [flag, path, clients @ ..] if flag == "--mount-at" => (path.as_encoded_bytes(), clients),
        [flag] if flag == "--mount-at" => return Err("--mount-at requires an absolute path".into()),
        clients => (b"/".as_slice(), clients),
    };
    let (graphics, additional) = match additional {
        [flag, graphics, clients @ ..] if flag == "--graphics" => {
            commands.push(graphics);
            (Some(read(graphics)?), clients)
        }
        [flag] if flag == "--graphics" => return Err("--graphics requires an ELF path".into()),
        clients => (None, clients),
    };
    let (network, mut additional) = match additional {
        [flag, driver, clients @ ..] if flag == "--network" || flag == "--network-service" => {
            commands.push(driver);
            (Some((read(driver)?, flag == "--network-service")), clients)
        }
        [flag] if flag == "--network" || flag == "--network-service" =>
            return Err(format!("{flag:?} requires an ELF path")),
        clients => (None, clients),
    };
    let client_name = Path::new(client).file_name().unwrap_or(client.as_os_str());
    let mut argv = vec![client_name.as_encoded_bytes()];
    let mut envp = Vec::new();
    while let Some((flag, rest)) = additional.split_first() {
        if flag != "--arg" && flag != "--env" {
            break;
        }
        let (value, remaining) = rest.split_first().ok_or_else(|| format!("{flag:?} requires a value"))?;
        let value = value.as_encoded_bytes();
        if flag == "--arg" {
            argv.push(value);
        } else {
            if value.starts_with(b"=") || !value.contains(&b'=') {
                return Err("--env expects NAME=VALUE with a nonempty name".into());
            }
            envp.push(value);
        }
        additional = remaining;
    }
    let launch = (argv.len() > 1 || !envp.is_empty()).then_some(Launch { argv: &argv, envp: &envp });
    if commands.len() + additional.len() > MAX_BOOT_TASKS {
        return Err(format!("image supports at most {MAX_BOOT_TASKS} boot tasks"));
    }
    commands.extend(additional);
    let additional = additional.iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let mut image = build_with_clients(&read(kernel)?, &read(client)?, &read(server)?, archive.as_deref(), graphics.as_deref(), &additional, mount_at, launch,
        network.as_ref().map(|(image, service)| BootNetwork { image, service: *service }),
    )?;
    for (slot, path) in commands.into_iter().enumerate() {
        let offset = BOOT_NAMES as usize + slot * NAME_BYTES;
        if let Some(name) = Path::new(path).file_name() {
            image[offset..offset + NAME_BYTES].copy_from_slice(&command_name(name.as_encoded_bytes()));
        }
    }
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
        let image = build_with_clients(&kernel, &client, &server, None, None, &[client.clone()], b"/", None, None).unwrap();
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
        assert_eq!(word(&image, BOOT_CLIENT_START), 0);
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
        assert_eq!(pte(&image, client_root, ENTROPY), 0);
        assert_eq!(pte(&image, second_client, ENTROPY), 0);
        assert_eq!(pte(&image, server_root, ENTROPY), ENTROPY | 0x13);
        assert_eq!(pte(&image, client_root, DISK), 0);
        assert_eq!(pte(&image, second_client, DISK), 0);
        assert_eq!(pte(&image, server_root, DISK), DISK | 0x17);
        for (slot, root) in [(0, client_root), (12, server_root), (24, second_client)] {
            assert_eq!(word(&image, BOOT_TASKS + slot + 4), PROGRAM_BASE);
            assert_eq!(word(&image, BOOT_TASKS + slot + 8), USER_STACK);
            assert_eq!(pte(&image, root, BOOT_TASKS), 0);
            assert_eq!(pte(&image, root, 0x300000), 0);
            assert_eq!(pte(&image, root, USER_STACK), 0);
        }
    }

    #[test]
    fn client_launch_block_is_private_and_contains_both_vectors() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        let launch = Launch { argv: &[b"client", b"one two"], envp: &[b"HOME=/root"] };
        let image = build_with_clients(&elf, &elf, &elf, None, None, &[elf.clone()], b"/", Some(launch), None).unwrap();
        assert_eq!(word(&image, BOOT_CLIENT_START), USER_STACK);
        let root = word(&image, BOOT_TASKS);
        let page = pte(&image, root, USER_STACK);
        assert_eq!(page & (PAGE - 1), 0x17);
        let frame = page & !(PAGE - 1);
        let words = (0..9).map(|i| word(&image, frame + i * 4)).collect::<Vec<_>>();
        assert_eq!(words, [1, 2, USER_STACK + 16, USER_STACK + 28,
                           USER_STACK + 36, USER_STACK + 43, 0, USER_STACK + 51, 0]);
        assert_eq!(word(&image, dcpu32_os_abi::BOOT_CLIENT_ENV_BYTES), 11);
        let strings = b"client\0one two\0HOME=/root\0";
        assert_eq!(&image[frame as usize + 36..frame as usize + 36 + strings.len()], strings);
        for slot in [1, 2] {
            let root = word(&image, BOOT_TASKS + 12 * slot);
            assert_eq!(pte(&image, root, USER_STACK), 0);
        }
    }

    #[test]
    fn client_launch_uses_the_same_byte_limit_as_exec() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        let mut argument = vec![b'x'; ARG_MAX - exec_argument_bytes(1, 1)];
        let launch = Launch { argv: &[&argument], envp: &[] };
        let image = build_with_clients(&elf, &elf, &elf, None, None, &[], b"/", Some(launch), None).unwrap();
        let root = word(&image, BOOT_TASKS);
        assert_ne!(pte(&image, root, USER_STACK + PAGE), 0);
        argument.push(b'x');
        let launch = Launch { argv: &[&argument], envp: &[] };
        let error = build_with_clients(&elf, &elf, &elf, None, None, &[], b"/", Some(launch), None).unwrap_err();
        assert!(error.contains("arguments and environment exceed"));
    }

    #[test]
    fn archive_profile_moves_disk_to_its_service_task() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        let image = build_with_clients(&elf, &elf, &elf, Some(&elf), None, &[elf.clone()], b"/", None, None).unwrap();
        assert_eq!(word(&image, BOOT_SERVICES), BOOT_ARCHIVE);
        assert_eq!(word(&image, BOOT_TASK_COUNT), 4);
        for (slot, devices) in [(0, (0, 0)), (1, (UART | 0x17, 0)), (2, (0, DISK | 0x17)), (3, (0, 0))] {
            let root = word(&image, BOOT_TASKS + 12 * slot);
            assert_eq!((pte(&image, root, UART), pte(&image, root, DISK)), devices);
            assert_eq!(pte(&image, root, ENTROPY), if slot as usize == SERVER_SLOT { ENTROPY | 0x13 } else { 0 });
            for page in [vm::P9_MMIO, vm::BLK_MMIO] {
                assert_eq!(pte(&image, root, page), if slot as usize == ARCHIVE_SLOT { page | 0x17 } else { 0 });
            }
            let extended_stack = pte(&image, root, USER_STACK - ARCHIVE_STACK_BYTES);
            assert_eq!(extended_stack != 0, slot as usize == ARCHIVE_SLOT);
            assert_eq!(pte(&image, root, USER_STACK - ARCHIVE_STACK_BYTES - PAGE), 0);
        }
    }

    #[test]
    fn mount_configuration_is_private_to_the_archive_server() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        let path = b"/storage/data";
        let image = build_with_clients(&elf, &elf, &elf, Some(&elf), None, &[], path, None, None).unwrap();
        let root = word(&image, BOOT_TASKS + 12 * ARCHIVE_SLOT as u32);
        let entry = pte(&image, root, BOOT_ARCHIVE_CONFIG);
        assert_eq!(entry & (PAGE - 1), 0x13);
        let page = (entry & !(PAGE - 1)) as usize;
        assert_eq!(&image[page..page + path.len() + 1], b"/storage/data\0");
        for slot in [0, SERVER_SLOT] {
            let root = word(&image, BOOT_TASKS + 12 * slot as u32);
            assert_eq!(pte(&image, root, BOOT_ARCHIVE_CONFIG), 0);
        }
        assert!(build_with_clients(&elf, &elf, &elf, Some(&elf), None, &[], b"/tmp/disk", None, None).is_err());
        assert!(build_with_clients(&elf, &elf, &elf, Some(&elf), None, &[], b"/PROC/disk", None, None).is_err());
        assert!(build_with_clients(&elf, &elf, &elf, None, None, &[], path, None, None).is_err());
    }

    #[test]
    fn graphics_aperture_is_mapped_only_into_its_own_nx_process() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        assert!(build_with_clients(&elf, &elf, &elf, None, Some(&elf), &[], b"/", None, None).is_err());
        let image = build_with_clients(&elf, &elf, &elf, Some(&elf), Some(&elf), &[elf.clone()], b"/", None, None).unwrap();
        assert_eq!(word(&image, BOOT_SERVICES), BOOT_ARCHIVE | BOOT_GRAPHICS);
        assert_eq!(word(&image, BOOT_TASK_COUNT), 5);
        for slot in 0..5 {
            let root = word(&image, BOOT_TASKS + 12 * slot as u32);
            let entropy = if matches!(slot, SERVER_SLOT | GRAPHICS_SLOT) { ENTROPY | 0x13 } else { 0 };
            assert_eq!(pte(&image, root, ENTROPY), entropy);
            for page in [vm::GPU_MMIO, vm::INPUT_MMIO, vm::SND_MMIO, HGC_REGS, SPEAKER].into_iter().chain((HGC_VRAM..HGC_VRAM + VRAM_SIZE as u32).step_by(PAGE as usize)) {
                assert_eq!(pte(&image, root, page), if slot == GRAPHICS_SLOT { page | 0x17 } else { 0 });
            }
            if slot == GRAPHICS_SLOT {
                assert_eq!(pte(&image, root, UART), 0);
                assert_eq!(pte(&image, root, DISK), 0);
            }
        }
    }

    #[test]
    fn ethernet_page_is_private_and_non_executable() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        for (archive, graphics) in [(None, None), (Some(elf.as_slice()), Some(elf.as_slice()))] {
            let network_slot = 2 + usize::from(archive.is_some()) + usize::from(graphics.is_some());
            let image = build_with_clients(
                &elf, &elf, &elf, archive, graphics, &[elf.clone()], b"/", None, Some(BootNetwork { image: &elf, service: false }),
            ).unwrap();
            assert_eq!(word(&image, BOOT_TASK_COUNT), (network_slot + 2) as u32);
            for slot in 0..network_slot + 2 {
                let root = word(&image, BOOT_TASKS + 12 * slot as u32);
                let expected = if slot == network_slot { ETHERNET | 0x17 } else { 0 };
                assert_eq!(pte(&image, root, ETHERNET), expected);
            }
        }
    }

    #[test]
    fn network_service_boot_flag_selects_the_same_slot_as_the_kernel() {
        let elf = example(PROGRAM_BASE, b"test", PAGE);
        for (archive, graphics) in [
            (None, None),
            (Some(elf.as_slice()), None),
            (Some(elf.as_slice()), Some(elf.as_slice())),
        ] {
            let image = build_with_clients(
                &elf, &elf, &elf, archive, graphics, &[elf.clone()], b"/", None,
                Some(BootNetwork { image: &elf, service: true }),
            ).unwrap();
            let services = word(&image, BOOT_SERVICES);
            let slot = dcpu32_os_abi::network_slot(services).unwrap();
            assert_eq!(word(&image, BOOT_TASK_COUNT), (slot + 2) as u32);
            let service = word(&image, BOOT_TASKS + 12 * slot as u32);
            let next_client = word(&image, BOOT_TASKS + 12 * (slot + 1) as u32);
            for task in 0..slot + 2 {
                let root = word(&image, BOOT_TASKS + 12 * task as u32);
                assert_eq!(pte(&image, root, vm::NET_MMIO), if task == slot { vm::NET_MMIO | 0x17 } else { 0 });
            }
            assert_eq!(pte(&image, service, ETHERNET), ETHERNET | 0x17);
            assert_eq!(pte(&image, service, ENTROPY), ENTROPY | 0x13);
            assert_ne!(pte(&image, service, USER_STACK - NETWORK_STACK_BYTES), 0);
            assert_eq!(pte(&image, service, USER_STACK - NETWORK_STACK_BYTES - PAGE), 0);
            assert_eq!(pte(&image, next_client, ETHERNET), 0);
            assert_eq!(pte(&image, next_client, ENTROPY), 0);
        }
    }

    #[test]
    fn posix_boot_can_preload_more_than_sixteen_mib() {
        let small = example(PROGRAM_BASE, b"boot", PAGE);
        let large = example(PROGRAM_BASE, b"app!", MIN_RAM);
        for archive in [None, Some(small.as_slice())] {
            let image = build_with_clients(
                &small, &large, &small, archive, None, &[], b"/", None, None,
            ).unwrap();
            assert!(image.len() > MIN_RAM as usize && image.len() < POSIX_RAM as usize);
            assert_eq!(word(&image, BOOT_FREE_RAM) as usize, image.len());
        }
    }

    #[test]
    fn graphics_boot_can_preload_more_than_posix_boot() {
        let small = example(PROGRAM_BASE, b"boot", PAGE);
        let large = example(PROGRAM_BASE, b"app!", POSIX_RAM);
        assert_eq!(
            build(&small, &large, &small).unwrap_err(),
            "insufficient guest RAM for ELF",
        );
        let image = build_with_clients(
            &small, &large, &small, Some(&small), Some(&small), &[], b"/", None, None,
        ).unwrap();
        assert!(image.len() > POSIX_RAM as usize && image.len() < GRAPHICS_RAM as usize);
        assert_eq!(word(&image, BOOT_FREE_RAM) as usize, image.len());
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
        let client_too_large = example(PROGRAM_BASE, b"test", POSIX_RAM);
        assert!(build(&valid, &client_too_large, &valid).is_err());
    }
}
