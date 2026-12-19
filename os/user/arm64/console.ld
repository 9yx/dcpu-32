ENTRY(user_entry)
SECTIONS {
    . = 0x40500000;
    .text : { KEEP(*(.entry)) *(.text .text.*) }
    .worker_fixture : { *(.worker_fixture) }
    /* Use the gap before DMA for immutable data, never for writable state. */
    .rodata 0x40760000 : { KEEP(*(.build_id)) *(.rodata .rodata.*) }
    .app_port : { *(.data.app_port) }
    .eh_frame_hdr : { *(.eh_frame_hdr) }
    .eh_frame : { *(.eh_frame) }
    ASSERT(. <= 0x40800000, "console constants overlap DMA")
    .dma 0x40800000 : { KEEP(*(.dma)) }
    .ufs_dma 0x40801000 : { KEEP(*(.ufs_dma)) . = 0x40804000; }
    ASSERT(SIZEOF(.dma) == 4096, "DWC3 needs one uncached page")
    .process 0x40804000 : { *(.process) . = 0x40904000; }
    .service_key : { KEEP(*(.service_key)) }
    ASSERT(ADDR(.service_key) == 0x40904000 && SIZEOF(.service_key) == 32, "invalid service key layout")
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) }
    /* Force objcopy to include zero-initialized storage in the flat image. */
    .end : { BYTE(0) }
}
