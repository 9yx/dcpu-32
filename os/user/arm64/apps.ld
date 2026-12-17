ENTRY(app_main)
PHDRS {
    code PT_LOAD FILEHDR PHDRS FLAGS(5);
    data PT_LOAD FLAGS(6);
}
SECTIONS {
    . = 0x42001000;
    .text : { KEEP(*(.entry)) *(.text .text.*) } :code
    .rodata : { *(.rodata .rodata.*) } :code
    ASSERT(. <= 0x42200000, "application text exceeds RX window")
    .data 0x42200000 : { *(.data .data.* .process) BYTE(0) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) } :data
    ASSERT(. <= 0x42400000, "application data exceeds RW window")
    /DISCARD/ : { *(.eh_frame*) }
}
