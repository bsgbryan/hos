// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Arm ARM (DDI 0487), VMSAv8-64, stage 1 lookup with a 64 KiB granule.
//! T0SZ=32 selects VA[31:29] at L2, VA[28:16] at L3 and a 16-bit offset.
//! Even an empty 512 MiB bank needs an L2 link: HOS checks for L3 faults.

#[cfg(test)]
use crate::descriptor;
#[cfg(not(test))]
#[path = "descriptor.rs"]
mod descriptor;

use super::controls::mair;
use crate::{common::BootMapping, memory::{FRAME_SIZE, mmu::{BootLayout, VA_BITS}}};
use descriptor::Memory;

const PAGES: usize = (1 << VA_BITS) / FRAME_SIZE;
const BANK: usize = FRAME_SIZE / size_of::<u64>();
const LINKS: usize = PAGES / BANK;
const _: () = assert!(FRAME_SIZE == 65536 && VA_BITS == 32 && LINKS == 8);

// The leaves occupy whole granules, so the short root is aligned too.
#[repr(C, align(65536))]
pub(super) struct BootTables {
  leaves: [u64; PAGES],
  root: [u64; LINKS],
}

impl BootTables {
  // Keep static initialization for the kernel without requiring a 64 KiB-aligned
  // constant in the host executable (Mach-O caps __TEXT alignment at 16 KiB).
  pub const fn empty() -> Self { Self { leaves: [0; PAGES], root: [0; LINKS] } }

  pub fn root_address(&self) -> u64 { self.root.as_ptr() as u64 }

  /// Build in final storage before translation. On error leave every bank
  /// disconnected; a retry overwrites all leaves, including holes.
  pub fn build(&mut self, layout: &BootLayout, mut ram: impl FnMut(usize) -> bool) -> Result<(), &'static str> {
    self.root = [0; LINKS];
    layout.validate()?;
    let mut links = [0; LINKS];
    for (link, bank) in links.iter_mut().zip(self.leaves.as_chunks::<BANK>().0) {
      *link = descriptor::table(bank.as_ptr() as u64)?;
    }
    for (index, slot) in self.leaves.iter_mut().enumerate() {
      let address = index * FRAME_SIZE;
      let mapping = layout.classify(address, || ram(address));
      let pa = address as u64;
      *slot = match mapping {
        BootMapping::Unmapped => 0,
        BootMapping::Code => descriptor::page(pa, Memory::Normal(mair::NORMAL), true, false)?,
        BootMapping::Ram => descriptor::page(pa, Memory::Normal(mair::NORMAL), false, true)?,
        BootMapping::Device => descriptor::page(pa, Memory::Device(mair::DEVICE), false, true)?,
      };
    }
    self.root = links;
    Ok(())
  }
}
