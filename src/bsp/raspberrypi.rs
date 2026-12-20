// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Top-level BSP file for the Raspberry Pi 3 and 4.

pub mod cpu;
pub mod driver;
mod interrupt;
pub(crate) use interrupt::{enable_worker, handle_worker_irq, notify_boot, send_ipi};
pub mod memory;

/// Board identification
pub fn board_name() -> &'static str {
  #[cfg(feature = "bsp_rpi3")]
  { "Raspberry Pi 3" }

  #[cfg(feature = "bsp_rpi4")]
  { "Raspberry Pi 4" }
}
