ENTRY(_start)
SECTIONS {
    . = 0x40080000;
    .text : { KEEP(*(.text.boot)) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    .user 0x40500000 : { KEEP(*(.user)) }
    .bss (NOLOAD) : {
        . = ALIGN(16);
        bss_start = .;
        *(.bss .bss.*)
        . = ALIGN(16);
        bss_end = .;
        . += 0x100000;
        client_sp = .;
        . += 0x200000;
        server_sp = .;
        . += 0x10000;
        monitor_sp = .;
        . += 0x800000;
        kernel_sp = .;
    }
    ASSERT(kernel_sp <= 0x41c00000, "kernel overlaps tablet FDT window")
    image_size = kernel_sp - _start;
}
