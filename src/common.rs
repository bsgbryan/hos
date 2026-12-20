// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2020-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! General purpose code

pub fn check_stack(bottom: usize, top: usize, sp: usize, code: usize) -> Result<(), &'static str> {
  if bottom >= top || top != code || sp <= bottom || sp > top {
    return Err("Boot stack outside linker bounds");
  }
  if (bottom | top | sp) & 15 != 0 {
    return Err("Boot stack is not 16-byte aligned");
  }
  Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub enum BootMapping {
  Code,
  Ram,
  Device,
  Unmapped,
}

/// PAR_EL1 reports the memory attribute in [63:56], physical page in [47:12],
/// or, on a fault, the fault status in [6:1]. HOS uses level 3 pages.
pub fn check_translation(addr: usize, mapping: BootMapping, read: u64, write: u64) -> Result<(), &'static str> {
  const PAGE: u64 = 0x0000_ffff_ffff_f000;
  const PERMISSION_FAULT_L3: u64 = (0b001111 << 1) | 1;
  let attr = match mapping {
    BootMapping::Unmapped => {
      const TRANSLATION_FAULT_L3: u64 = (0b000111 << 1) | 1;
      return if read & 0x7f == TRANSLATION_FAULT_L3 && write & 0x7f == TRANSLATION_FAULT_L3 {
        Ok(())
      } else {
        Err("Expected level 3 translation faults")
      };
    }
    BootMapping::Device => 0x04, // Device-nGnRE
    BootMapping::Code | BootMapping::Ram => 0xff, // Normal, write-back, read/write allocate
  };
  let expected = (attr << 56) | (addr as u64 & PAGE);
  let matches = |result: u64| result & ((0xff << 56) | PAGE | 1) == expected;
  if !matches(read) { return Err("Unexpected read mapping or attributes"); }
  let valid_write = match mapping {
    BootMapping::Code => write & 0x7f == PERMISSION_FAULT_L3,
    _ => matches(write),
  };
  if !valid_write { return Err("Unexpected write mapping or permissions"); }
  Ok(())
}

/// The remainder is below a u32 frequency, so scaling it by 10^9 fits in u64.
pub fn counter_duration(ticks: u64, frequency: core::num::NonZeroU32) -> core::time::Duration {
  let hz = u64::from(frequency.get());
  let nanos = (ticks % hz) * 1_000_000_000 / hz;
  core::time::Duration::new(ticks / hz, nanos as u32)
}

/// Convert a size into a human-readable format
pub const fn size_human_readable_ceil(size: usize) -> (usize, &'static str) {
  const KIB: usize = 1024;
  const MIB: usize = KIB * 1024;
  const GIB: usize = MIB * 1024;

  if      (size / GIB) > 0 { (size.div_ceil(GIB), "GiB" ) }
  else if (size / MIB) > 0 { (size.div_ceil(MIB), "MiB" ) }
  else if (size / KIB) > 0 { (size.div_ceil(KIB), "KiB" ) }
  else                     { (size,               "Byte") }
}