// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2020-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS installs one immutable identity map before handing frames to the allocator.

#[path = "../_arch/aarch64/memory/mmu.rs"]
mod arch_mmu;
mod layout;

pub(crate) use arch_mmu::{enable_worker_mmu, mmu, verify_translation};
pub(crate) use layout::{BootLayout, VA_BITS};

#[derive(Debug)]
pub enum MMUEnableError {
  AlreadyEnabled,
  Other(&'static str),
}

impl core::fmt::Display for MMUEnableError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.write_str(match self {
      Self::AlreadyEnabled => "MMU is already initialized",
      Self::Other(reason) => reason,
    })
  }
}

pub mod interface {
  pub trait MMU {
    /// # Safety
    /// Boot core only, at EL1 with interrupts masked, before releasing workers
    /// or issuing any frames. The current PC and stack must survive the switch.
    unsafe fn enable_mmu_and_caching(&self, frames: &crate::memory::Frames, layout: &super::BootLayout) -> Result<(), super::MMUEnableError>;
    fn is_enabled(&self) -> bool;
  }
}
