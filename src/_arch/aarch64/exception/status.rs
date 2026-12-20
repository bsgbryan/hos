// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Saved exception state and register decoding, independent of privileged instructions.

use core::fmt::{Display, Formatter, Result, Write};

pub(crate) const DEBUG: u64 = 1 << 9;
pub(crate) const SERROR: u64 = 1 << 8;
pub(crate) const IRQ: u64 = 1 << 7;
pub(crate) const FIQ: u64 = 1 << 6;

pub(crate) const fn masked(daif: u64, mask: u64) -> bool {
  daif & mask != 0
}

pub(crate) const fn mask_str(masked: bool) -> &'static str {
  if masked { "Masked" } else { "Unmasked" }
}

pub(crate) const fn current_el(raw: u64) -> u64 {
  (raw >> 2) & 3
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route { Synchronous, Irq, UnsupportedStack, Fatal }

// Only EL1h can resume. FIQ slots park in assembly; reject those tags
// defensively here, along with lower-EL origins and malformed tags.
pub(crate) const fn route(slot: usize) -> Route {
  match slot {
    4 => Route::Synchronous,
    5 => Route::Irq,
    0 | 1 | 3 => Route::UnsupportedStack,
    _ => Route::Fatal,
  }
}

#[repr(transparent)]
pub(crate) struct SpsrEL1(pub(crate) u64);

/// Human-readable SPSR_EL1
impl Display for SpsrEL1 {
  fn fmt(&self, f: &mut Formatter<'_>) -> Result {
    // Raw value
    writeln!(f, "SPSR_EL1: {:#010x}", self.0)?;

    let to_flag_str = |x| -> &'static str {
      if x { "Set" } else { "Not set" }
    };

    writeln!(f, "Flags:")?;
    writeln!(f, "Negative (N): {}", to_flag_str(self.0 & (1 << 31) != 0))?;
    writeln!(f, "Zero     (Z): {}", to_flag_str(self.0 & (1 << 30) != 0))?;
    writeln!(f, "Carry    (C): {}", to_flag_str(self.0 & (1 << 29) != 0))?;
    writeln!(f, "Overflow (V): {}", to_flag_str(self.0 & (1 << 28) != 0))?;

    writeln!(f, "Exception Handling State:")?;
    writeln!(f, "Debug  (D): {}", mask_str(masked(self.0, DEBUG)))?;
    writeln!(f, "SError (A): {}", mask_str(masked(self.0, SERROR)))?;
    writeln!(f, "IRQ    (I): {}", mask_str(masked(self.0, IRQ)))?;
    writeln!(f, "FIQ    (F): {}", mask_str(masked(self.0, FIQ)))?;

    write!(f, "Illegal Execution State (IL): {}", to_flag_str(self.0 & (1 << 20) != 0))
  }
}

#[repr(transparent)]
pub(crate) struct EsrEL1(pub(crate) u64);

impl EsrEL1 {
  const DATA_ABORT_CURRENT_EL: u64 = 0x25;

  pub(crate) const fn exception_class(&self) -> u64 {
    (self.0 >> 26) & 0x3f
  }

  pub(crate) const fn iss(&self) -> u64 {
    self.0 & 0x01ff_ffff
  }

  pub(crate) const fn current_data_abort(&self) -> bool {
    self.exception_class() == Self::DATA_ABORT_CURRENT_EL
  }

  // Preserve the class-only FAR reporting policy, independent of ISS.
  pub(crate) const fn fault_address_valid(&self) -> bool {
    matches!(self.exception_class(),
      0x20..=0x22 | // Instruction aborts and PC alignment fault
      0x24 | Self::DATA_ABORT_CURRENT_EL |
      0x34 | 0x35   // Watchpoints
    )
  }
}

/// Human-readable ESR_EL1
impl Display for EsrEL1 {
  fn fmt(&self, f: &mut Formatter<'_>) -> Result {
    // Raw print of entire register
    writeln!(f, "ESR_EL1: {:#010x}", self.0)?;

    // Raw print of Exception Class
    write!(f, "Exception Class (EC): {:#x}", self.exception_class())?;

    // Exception Class
    let ec_translation = if self.current_data_abort() { "Data Abort; current EL" } else { "N/A" };
    writeln!(f, " - {}", ec_translation)?;

    // Raw print of instruction specific syndrome
    write!(f, " Instruction Specific Syndrome (ISS): {:#x}", self.iss())
  }
}

/// The exception context as it is stored on the stack on exception entry
#[repr(C)]
pub(crate) struct ExceptionContext {
  /// General Purpose Registers
  pub(crate) gpr: [u64; 30],

  /// The Link Register; aka x30
  pub(crate) lr: u64,

  /// Exception Link Register; The Program Counter at the time the exception happened
  pub(crate) elr_el1: u64,

  /// Saved Program Status
  pub(crate) spsr_el1: SpsrEL1,

  /// Exception Syndrome Register
  pub(crate) esr_el1: EsrEL1,
}

impl ExceptionContext {
  pub(crate) fn write_to(&self, f: &mut impl Write, read_far: impl FnOnce() -> u64) -> Result {
    writeln!(f, "{}", self.esr_el1)?;
    writeln!(f, "ELR_EL1: {:#018x}", self.elr_el1)?;

    if self.esr_el1.fault_address_valid() {
      writeln!(f, "FAR_EL1 {:#018x}", read_far())?;
    }

    writeln!(f, "{}", self.spsr_el1)?;
    writeln!(f)?;
    writeln!(f, "General Purpose Registers:")?;

    let alternating = |x| -> &'static str {
      if x % 2 == 0 { "   " } else { "\n" }
    };

    // Print two registers per line
    for (i, reg) in self.gpr.iter().enumerate() {
      write!(f, "x{: <2}: {: >#018x}{}", i, reg, alternating(i))?;
    }

    write!(f, "lr: {:#018x}", self.lr)
  }
}
