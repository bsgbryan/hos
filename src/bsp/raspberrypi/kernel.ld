/* SPDX-License-Identifier: MIT OR Apache-2.0
 *
 * Copyright (c) 2018-2022 Andre Richter <andre.o.richter@gmail.com>
 * Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
 * Modified for HOS; based on Rust Raspberry Pi OS Tutorials.
 */

/* HOS identity map. Pi AArch64 firmware loads the raw image at 512 KiB;
 * Arm DDI 0487 requires VBAR_EL1[10:0] zero. Keep NOLOAD reservations
 * out of that image and the RX/RW boundary on an HOS translation granule. */
PAGE_SIZE = 64K;
PAGE_MASK = PAGE_SIZE - 1;
__rpi_phys_dram_start_addr = 0;
__rpi_phys_binary_load_addr = 0x80000;
ENTRY(_start)

PHDRS {
    primary PT_LOAD FLAGS(6);
    image   PT_LOAD FLAGS(5);
    mutable PT_LOAD FLAGS(6);
}

SECTIONS {
    .boot_core_stack (__rpi_phys_dram_start_addr + PAGE_SIZE) (NOLOAD) : {
        __boot_core_stack_start = .;
        . = __rpi_phys_binary_load_addr;
        __boot_core_stack_end_exclusive = .;
    } :primary
    ASSERT(SIZEOF(.boot_core_stack) >= PAGE_SIZE, "Boot stack too small")

    .entry __rpi_phys_binary_load_addr : {
        __code_start = .;
        KEEP(*(.hos.entry))
        KEEP(*(.hos.identity))
        /* Indexed by validated Aff0; assembly need not know the page size. */
        . = ALIGN(8);
        __stack_tops = .;
        QUAD(__boot_core_stack_end_exclusive)
        QUAD(__worker_base + 2 * PAGE_SIZE)
        QUAD(__worker_base + 4 * PAGE_SIZE)
        QUAD(__kernel_end)
    } :image
    ASSERT(_start == __boot_core_stack_end_exclusive && _start == __code_start,
           "Firmware entry must be first byte above boot stack")
    ASSERT((_start & PAGE_MASK) == 0, "Unaligned firmware entry")

    .vectors : ALIGN(2048) {
        __exception_vector_table_start = .;
        KEEP(*(.hos.vectors))
    } :image
    ASSERT(SIZEOF(.vectors) == 2048, "Expected sixteen 128-byte EL1 vectors")
    .text : { *(.text*) } :image
    .rodata : { *(.rodata*) } :image
    . = ALIGN(PAGE_SIZE);
    __code_end_exclusive = .;

    .data : { *(.data*) } :mutable
    .got : { *(.got*) } :mutable
    ASSERT(SIZEOF(.got) == 0, "Relocation support not expected")
    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss*)
        . = ALIGN(16);
        __bss_end_exclusive = .;
    } :mutable
    ASSERT((__bss_start & 15) == 0 && (__bss_end_exclusive & 15) == 0, "BSS requires 16-byte alignment")

    .worker_stacks (NOLOAD) : ALIGN(PAGE_SIZE) {
        __worker_base = .;
        . += 6 * PAGE_SIZE; /* guard, stack for each of Aff0 1..3 */
        __kernel_end = .;
    } :mutable
    /DISCARD/ : { *(.comment*) }
}
