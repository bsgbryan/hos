// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Architectural virtual memory translation table
//! 
//! Only 64KiB granule is supported
//! 
//! # Overview
//! 
//! Since arch modules are imported into generic modules using the path attribute,
//! the path of this file is: `crate::memory::translation_table::arch_translation_table`

#[path = "descriptor.rs"]
mod descriptor;

use crate::{
  bsp,
  memory::mmu::{
    arch_mmu::{
      mair, Granule512MiB, Granule64KiB
    }, AccessPermissions, AttributeFields, MemAttributes
  }
};

/// A table descriptor for the 512MiB aperature
/// The output points to the next table
#[derive(Copy, Clone)]
#[repr(C)]
struct TableDescriptor {
  value: u64,
}

/// A page descriptor with a 64KiB aperature
/// The output points to physical memory
#[derive(Copy, Clone)]
#[repr(C)]
struct PageDescriptor {
  value: u64,
}

trait StartAddr {
  fn phys_start_addr_u64(&self) -> u64;
  fn phys_start_addr_usize(&self) -> usize;
}

const NUM_LVL2_TABLES: usize = bsp::memory::mmu::KernelAddrSpace::SIZE >> Granule512MiB::SHIFT;

/// Big monolithic struct for storing the translation tables
/// Individual levels must be 64 KiB alogned - so lvl3 is put first
#[repr(C)]
#[repr(align(65536))]
pub struct FixedSizeTranslationTable<const NUM_TABLES: usize> {
  /// Page descriptors; each entry describes a 64 KiB memory window (aperature)
  lvl3: [[PageDescriptor; 8192]; NUM_TABLES],

  /// Table descriptors; each describes a 512 MiB memory window (aperature)
  lvl2: [TableDescriptor; NUM_TABLES],
}

/// A translation table type for kernel space
pub type KernelTranslationTable = FixedSizeTranslationTable<NUM_LVL2_TABLES>;

// The binary is still identity mapped, so we don't need to convert here
impl<T, const N: usize> StartAddr for [T; N] {
  fn   phys_start_addr_u64(&self) -> u64   {self as *const T as u64   }
  fn phys_start_addr_usize(&self) -> usize {self as *const T as usize }
}

impl TableDescriptor {
  /// Create an instance
  /// Descriptor is invalid by default
  pub const fn new_zeroed() -> Self { Self { value: 0 } }

  fn from_next_lvl_table_addr(address: usize) -> Result<Self, &'static str> {
    Ok(Self { value: descriptor::table(address as u64)? })
  }
}

impl PageDescriptor {
  pub const fn new_zeroed() -> Self { Self { value: 0 } }

  fn from_output_addr(address: usize, attrs: &AttributeFields) -> Result<Self, &'static str> {
    let memory = match attrs.mem_attributes {
      MemAttributes::CacheableDRAM => descriptor::Memory::Normal(mair::NORMAL),
      MemAttributes::Device => descriptor::Memory::Device(mair::DEVICE),
    };
    let read_only = match attrs.acc_perms {
      AccessPermissions::ReadOnly => true,
      AccessPermissions::ReadWrite => false,
    };
    let value = descriptor::page(address as u64, memory, read_only, attrs.execute_never)?;
    Ok(Self { value })
  }
}

impl<const NUM_TABLES: usize> FixedSizeTranslationTable<NUM_TABLES> {
  /// Create an instance
  pub const fn new() -> Self {
    // Can't have a zero-sized address space
    assert!(NUM_TABLES > 0);

    Self {
      lvl3: [[PageDescriptor::new_zeroed(); 8192]; NUM_TABLES],
      lvl2: [TableDescriptor::new_zeroed(); NUM_TABLES],
    }
  }

  /// Iterates over all static translation table entries and fills them
  /// 
  /// # Safety
  /// 
  /// Modifies a `static mut`; ensure it only happens from here
  pub unsafe fn populate_tt_entries(&mut self, frames: &crate::memory::Frames) -> Result<(), &'static str> {
    for (l2_nr, l2_entry) in self.lvl2.iter_mut().enumerate() {
      *l2_entry = TableDescriptor::from_next_lvl_table_addr(self.lvl3[l2_nr].phys_start_addr_usize())?;

      for (l3_nr, l3_entry) in self.lvl3[l2_nr].iter_mut().enumerate() {
        let virt_addr =
          (l2_nr << Granule512MiB::SHIFT)
          +
          (l3_nr << Granule64KiB::SHIFT);
        
        *l3_entry = match bsp::memory::mmu::virt_mem_layout().virt_addr_properties(virt_addr, frames)? {
          Some((addr, attrs)) => PageDescriptor::from_output_addr(addr, &attrs)?,
          None => PageDescriptor::new_zeroed(),
        };
      }
    }

    Ok(())
  }

  /// The translation table's base address to be used for programming the MMU
  pub fn phys_base_address(&self) -> u64 { self.lvl2.phys_start_addr_u64() }
}
