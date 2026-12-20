// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2022 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

// HOS Pi 3/4: two firmware entry addresses, one stackless return path.
// Arm DDI 0487: CurrentEL, MPIDR_EL1, SP_EL1 and ERET. AAPCS64: x0
// carries the Rust argument, SP is 16-byte aligned. Neither entry returns.
.section .hos.entry, "ax"
.global _start, _worker_start
.type _start, %function
_start:
  mov w5, wzr
  b .Ladmit
.size _start, . - _start

.type _worker_start, %function
_worker_start:
  mov w5, #1
.size _worker_start, . - _worker_start

.Ladmit:
  mrs x1, CurrentEL
  cmp x1, #8
  b.ne .Lpark
  msr daifset, #15
  mrs x1, MPIDR_EL1
  and x1, x1, #0xff             // Full Aff0: never alias a fifth CPU onto stack 0.
  cmp x1, #3
  b.hi .Lpark
  mrs x2, CNTFRQ_EL0
  cbz w2, .Lpark
  ldr x2, BOOT_CORE_ID
  cmp x1, x2
  cset w3, ne
  cmp w3, w5                    // Wrong entry for this core: no stores allowed.
  b.ne .Lpark
  cbnz w5, .Lsecondary

  // Keep firmware x0 live. Linker guarantees whole 16-byte pairs, even
  // for empty BSS. No cache-line zero instruction or cacheable RAM assumed.
  adrp x2, __bss_start
  add x2, x2, :lo12:__bss_start
  adrp x3, __bss_end_exclusive
  add x3, x3, :lo12:__bss_end_exclusive
  cmp x2, x3
  b.eq .Lprimary
.Lclear:
  stp xzr, xzr, [x2], #16
  cmp x2, x3
  b.lo .Lclear
.Lprimary:
  adrp x4, {primary}
  add x4, x4, :lo12:{primary}
  b .Llaunch

.Lsecondary:
  dsb sy                        // Firmware observed release_workers' spin slot.
  mov x0, x1
  adrp x4, {worker}
  add x4, x4, :lo12:{worker}

.Llaunch:
  adr x2, __stack_tops
  ldr x2, [x2, x1, lsl #3]
  msr sp_el1, x2
  mov x3, #{execution}
  msr hcr_el2, x3
  isb
  mov x3, #{timer}
  msr cnthctl_el2, x3
  msr cntvoff_el2, xzr
  mov x3, #{status}
  msr spsr_el2, x3
  msr elr_el2, x4
  eret
.Lpark:
  wfe
  b .Lpark
