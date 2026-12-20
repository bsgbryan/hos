// SPDX-License-Identifier: MIT OR Apache-2.0

//! Arm A-profile stage-1 EL1 register fields, independent of register access.

pub mod mair {
  pub const DEVICE: u64 = 0;
  pub const NORMAL: u64 = 1;
}

// Device-nGnRE; normal inner/outer write-back, non-transient, read/write allocate.
pub const MAIR: u64 = (0x04 << (8 * mair::DEVICE)) | (0xff << (8 * mair::NORMAL));

pub const fn tcr(va_bits: usize) -> u64 {
  // TBI0 = 0 (use top byte), A1 = 0 (ASID from TTBR0).
  (0b010 << 32)  // IPS: 40-bit physical addresses
    | (1 << 23)  // EPD1: disable TTBR1 walks
    | (0b01 << 14) // TG0: 64 KiB
    | (0b11 << 12) // SH0: inner shareable
    | (0b01 << 10) | (0b01 << 8) // ORGN0, IRGN0: write-back, read/write allocate
    | ((64 - va_bits) as u64 & 0x3f) // T0SZ
}

pub const fn ttbr0(base: u64) -> u64 {
  base & 0x0000_ffff_ffff_fffe // BADDR[47:1], ASID and CnP clear
}

pub const fn supports_64k(mmfr0: u64) -> bool {
  (mmfr0 >> 24) & 0xf == 0 // ID_AA64MMFR0_EL1.TGran64
}

pub const MMU: u64 = 1;
pub const MMU_AND_CACHES: u64 = MMU | (1 << 2) | (1 << 12); // SCTLR_EL1.M, C, I

pub const fn enabled(sctlr: u64) -> bool {
  sctlr & MMU_AND_CACHES == MMU_AND_CACHES
}
