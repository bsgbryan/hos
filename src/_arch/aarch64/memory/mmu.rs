// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS EL1 handoff. Arm ARM (DDI 0487), VMSAv8-64 translation table walks
//! and synchronization; AArch64 system registers (DDI 0601), TCR_EL1,
//! TTBR0_EL1, MAIR_EL1, SCTLR_EL1, ID_AA64MMFR0_EL1 and PAR_EL1.

#[path = "mmu_controls.rs"]
mod controls;
#[path = "mmu/translation_table.rs"]
mod translation_table;

use core::{arch::asm, intrinsics::unlikely};
use crate::{bsp, memory::Frames};
use super::{MMUEnableError, VA_BITS, interface::MMU};
use translation_table::BootTables;

// Zero-initialized BSS. Core 0 is the sole writer until release; thereafter
// only shared references and hardware walks are permitted.
static mut TABLES: BootTables = BootTables::empty();
struct El1;

pub fn mmu() -> &'static impl MMU { &El1 }

/// AT probes permissions without reading or writing the target (including MMIO).
pub fn verify_translation(addr: usize, mapping: crate::common::BootMapping) -> Result<(), &'static str> {
  let (read, write): (u64, u64);
  // SAFETY: executing core at EL1, interrupts masked; PAR_EL1 is scratch here.
  unsafe {
    core::arch::asm!(
      "at s1e1r, {addr}", "isb", "mrs {read}, par_el1",
      "at s1e1w, {addr}", "isb", "mrs {write}, par_el1",
      addr = in(reg) addr, read = out(reg) read, write = out(reg) write,
      options(nostack, preserves_flags),
    );
  }
  crate::common::check_translation(addr, mapping, read, write)
}

#[inline(always)]
fn sctlr() -> u64 {
  let value: u64;
  unsafe { asm!("mrs {}, sctlr_el1", out(reg) value, options(nostack, preserves_flags)) };
  value
}

/// # Safety
/// EL1, interrupts masked, identity-mapped PC and stack, immutable tables
/// published by DSB. Each core installs the same root in its own registers.
unsafe fn install() -> Result<(), MMUEnableError> {
  let ptr = &raw const TABLES;
  let tables = unsafe { &*ptr };
  let enable = sctlr() | controls::MMU_AND_CACHES;
  unsafe {
    asm!(
      "msr mair_el1, {attributes}",
      "msr ttbr0_el1, {root}",
      "msr tcr_el1, {walk}",
      "isb",
      "msr sctlr_el1, {enable}",
      "isb",
      attributes = in(reg) controls::MAIR,
      root = in(reg) controls::ttbr0(tables.root_address()),
      walk = in(reg) controls::tcr(VA_BITS),
      enable = in(reg) enable,
      options(nostack, preserves_flags),
    );
  }
  if !controls::enabled(sctlr()) { return Err(MMUEnableError::Other("MMU or caches not enabled")); }
  Ok(())
}

impl MMU for El1 {
  fn is_enabled(&self) -> bool { sctlr() & controls::MMU != 0 }

  unsafe fn enable_mmu_and_caching(&self, frames: &Frames) -> Result<(), MMUEnableError> {
    if unlikely(self.is_enabled()) { return Err(MMUEnableError::AlreadyEnabled); }
    let features: u64;
    unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) features, options(nostack, preserves_flags)) };
    if unlikely(!controls::supports_64k(features)) {
      return Err(MMUEnableError::Other("Translation granule not supported by hardware"));
    }

    let layout = bsp::memory::mmu::virt_mem_layout();
    let ptr = &raw mut TABLES;
    let tables = unsafe { &mut *ptr };
    tables.build(&layout, |address| frames.maps_ram(address, layout.kernel_end))
      .map_err(MMUEnableError::Other)?;
    // Publish before SEV, but write the firmware spin table before installing
    // the null guard on this core.
    unsafe {
      asm!("dsb sy", options(nostack, preserves_flags));
      bsp::cpu::release_workers();
      install()
    }
  }
}

/// # Safety
/// Once per secondary at EL1 after the boot core's release barrier.
pub(crate) unsafe fn enable_worker_mmu() -> Result<(), MMUEnableError> {
  unsafe { install() }
}
