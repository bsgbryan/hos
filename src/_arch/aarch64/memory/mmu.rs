// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Memory Management Unit driver
//! 
//! Only 64KiB granule is supported
//! 
//! # Overview
//! 
//! Since arch modules are imported into generic modules using the path attribute,
//! the path of this file is: `crate::memory::mmu::arch_mmu`

use core::{arch::asm, intrinsics::unlikely};

#[path = "mmu_controls.rs"]
mod controls;
pub use controls::mair;

use crate::{
  bsp,
  memory,
  memory::mmu::{
    translation_table::KernelTranslationTable,
    TranslationGranule,
  },
};

struct MemoryManagementUnit;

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

pub type Granule512MiB = TranslationGranule<{ 512 * 1024 * 1024 }>;
pub type Granule64KiB  = TranslationGranule<{  64 * 1024        }>;

#[inline(always)]
fn sctlr() -> u64 {
  let value: u64;
  unsafe { asm!("mrs {}, sctlr_el1", out(reg) value, options(nostack, preserves_flags)) };
  value
}

/// The kernel translation tables
/// 
/// # Safety
/// 
/// Supposed to land in `.bss` so ensure that all initial member values boil down to `0`
static mut KERNEL_TABLES: KernelTranslationTable = KernelTranslationTable::new();

static MMU: MemoryManagementUnit = MemoryManagementUnit;

impl<const AS_SIZE: usize> memory::mmu::AddressSpace<AS_SIZE> {
  /// Checks for architectural restrictions
  pub const fn arch_address_space_size_sanity_checks() {
    assert!(AS_SIZE.is_multiple_of(Granule512MiB::SIZE));

    // Check for 48 bit virtual address size as maximum;
    // which is supported by any ARMv8 version
    assert!(AS_SIZE <= (1 << 48));
  }
}

impl MemoryManagementUnit {
  fn activate(&self, base: u64) -> Result<(), MMUEnableError> {
    unsafe { asm!("msr ttbr0_el1, {}", in(reg) controls::ttbr0(base), options(nostack, preserves_flags)) };

    self.configure_translation_control();

    // Force all previous changes to be seen before the MMU is enabled
    unsafe { asm!("isb", options(nostack, preserves_flags)) };

    // Preserve all other control bits and synchronize before reading back.
    let value = sctlr() | controls::MMU_AND_CACHES;
    unsafe { asm!("msr sctlr_el1, {}", "isb", in(reg) value, options(nostack, preserves_flags)) };

    if !controls::enabled(sctlr()) {
      return Err(MMUEnableError::Other("MMU or caches not enabled"));
    }
    Ok(())
  }

  fn set_up_mair(&self) {
    unsafe { asm!("msr mair_el1, {}", in(reg) controls::MAIR, options(nostack, preserves_flags)) };
  }

  /// Configure various settings for stage 1 of the EL1 translation regime
  fn configure_translation_control(&self) {
    const TCR: u64 = controls::tcr(bsp::memory::mmu::KernelAddrSpace::SIZE_SHIFT);
    unsafe { asm!("msr tcr_el1, {}", in(reg) TCR, options(nostack, preserves_flags)) };
  }
}

/// Get a reference to the MMU instance
pub fn mmu() -> &'static impl memory::mmu::interface::MMU { &MMU }

use memory::mmu::MMUEnableError;

impl memory::mmu::interface::MMU for MemoryManagementUnit {
  unsafe fn enable_mmu_and_caching(&self, frames: &crate::memory::Frames) -> Result<(), MMUEnableError> {
    if unlikely(self.is_enabled()) { return Err(MMUEnableError::AlreadyEnabled); }

    // Fail early if translation granule is not supported
    let mmfr0: u64;
    unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nostack, preserves_flags)) };
    if unlikely(!controls::supports_64k(mmfr0)) {
      return Err(MMUEnableError::Other("Translation granule not supported by hardware"));
    }

    // Prepare the memory attribute indirection register
    self.set_up_mair();

    let tables_ptr = &raw mut KERNEL_TABLES;
    // SAFETY: only the boot core runs, before enabling translation. No further
    // writes are permitted once the hardware can walk these tables.
    let tables = unsafe { &mut *tables_ptr };
    unsafe { tables.populate_tt_entries(frames) }.map_err(MMUEnableError::Other)?;
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
    let base = tables.phys_base_address();
    // The spin table becomes inaccessible once the null guard goes live.
    unsafe { bsp::cpu::release_workers() };
    self.activate(base)
  }

  #[inline(always)]
  fn is_enabled(&self) -> bool { sctlr() & controls::MMU != 0 }
}

/// # Safety
/// Once per secondary at EL1, after core 0 has published immutable tables.
pub(crate) unsafe fn enable_worker_mmu() -> Result<(), MMUEnableError> {
  let ptr = &raw const KERNEL_TABLES;
  let tables = unsafe { &*ptr };
  MMU.set_up_mair();
  MMU.activate(tables.phys_base_address())
}
