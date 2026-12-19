ENTRY(_start)
SECTIONS {
    . = 0x40080000;
    .text : { KEEP(*(.text.boot)) *(.text .text.*) }
    . = ALIGN(4096);
    text_end = .;
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    .roots ALIGN(4096) : { *(.process_roots) }
    ASSERT(. <= 0x404ff000, "process tables overlap EL0 code")
    .fixture 0x404ff000 : { KEEP(*(.fixture)) }
    .user 0x40500000 : { KEEP(*(.user)) }
    user_end = ALIGN(4096);
    .bss (NOLOAD) : {
        . = ALIGN(4096);
        bss_start = .;
        *(.bss .bss.*)
        . = ALIGN(4096);
        cpu_mail_start = .;
        *(.cpu_mail)
        . = ALIGN(4096);
        batch_stacks = .;
        . += 7 * 4096;
        . = ALIGN(4096);
        shared_start = .;
        *(.rendezvous)
        . = ALIGN(4096);
        snapshot_start = .;
        *(.snapshot)
        . = ALIGN(4096);
        . += 0x100000;
        client_sp = .;
        . += 0x200000;
        server_sp = .;
        . += 0x10000;
        monitor_sp = .;
        /* Keep all EL0 stack addresses fixed. Reserve the low end of the
           privileged area for immutable per-bank service translations. */
        *(.service_roots)
        bss_end = .;
        . = monitor_sp + 0x600000;
        kernel_sp = .;
    }
    ASSERT(kernel_sp - bss_end >= 0x5c0000, "service roots encroach on EL1 stack")
    ASSERT(snapshot_start - shared_start <= 4096, "rendezvous exceeds one page")
    ASSERT(kernel_sp <= 0x41c00000, "kernel overlaps tablet FDT window")
    image_size = kernel_sp - _start;
}
