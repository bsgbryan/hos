// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2022 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

// Arm ARM DDI 0487, AArch64 exception vectors: four origins, each
// sync/IRQ/FIQ/SError. HOS never services FIQ; park without touching SP.
// Save the two argument registers before using x1 as the slot number.
.section .hos.vectors, "ax"
.irp slot, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
  .if (\slot & 3) == 2
    1: wfe
    b 1b
  .else
    stp x0, x1, [sp, #-{bytes}]!
    mov x1, #\slot
    b .Lcapture
  .endif
  .balign 128
.endr

// AAPCS64 soft-float. An interrupt can land between any two instructions,
// so preserve even caller-saved registers. Generate both halves from one map.
.macro hos_pairs op
  \op x2,  x3,  [sp, #16]
  \op x4,  x5,  [sp, #32]
  \op x6,  x7,  [sp, #48]
  \op x8,  x9,  [sp, #64]
  \op x10, x11, [sp, #80]
  \op x12, x13, [sp, #96]
  \op x14, x15, [sp, #112]
  \op x16, x17, [sp, #128]
  \op x18, x19, [sp, #144]
  \op x20, x21, [sp, #160]
  \op x22, x23, [sp, #176]
  \op x24, x25, [sp, #192]
  \op x26, x27, [sp, #208]
  \op x28, x29, [sp, #224]
.endm

.section .text.hos_trap, "ax"
.Lcapture:
  hos_pairs stp
  mrs x2, elr_el1
  mrs x3, spsr_el1
  mrs x4, esr_el1
  stp x30, x2, [sp, #{link}]
  stp x3, x4, [sp, #{status}]
  mov x0, sp
  bl {dispatch}

  // Rust may edit both the resume PC and the register result of a probe.
  ldp x30, x2, [sp, #{link}]
  ldr x3, [sp, #{status}]
  msr elr_el1, x2
  msr spsr_el1, x3
  hos_pairs ldp
  ldp x0, x1, [sp], #{bytes}
  eret
