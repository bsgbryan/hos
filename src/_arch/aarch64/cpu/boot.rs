// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS Pi firmware → EL1 contract. See Arm ARM DDI 0487, AArch64
//! exception return and Generic Timer controls; tutorial lineage in THIRD_PARTY.md.
//! No compiler-generated code runs until ERET selects the core's EL1 stack.

#[path = "boot_controls.rs"]
mod controls;

core::arch::global_asm!(
  include_str!("boot.s"),
  primary = sym crate::kernel_init,
  worker = sym crate::smp::worker_entry,
  timer = const controls::CNTHCTL_EL2,
  execution = const controls::HCR_EL2,
  status = const controls::SPSR_EL2,
);
