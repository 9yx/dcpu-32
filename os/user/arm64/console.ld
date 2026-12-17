ENTRY(user_entry)
SECTIONS {
    . = 0x40500000;
    .text : { KEEP(*(.entry)) *(.text .text.*) }
    .dma 0x40700000 : { KEEP(*(.dma)) }
    ASSERT(SIZEOF(.dma) == 4096, "DWC3 needs one uncached page")
    .rodata : { KEEP(*(.build_id)) *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) }
    /* Force objcopy to include zero-initialized storage in the flat image. */
    .end : { BYTE(0) }
}
