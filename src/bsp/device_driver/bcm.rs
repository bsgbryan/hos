// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Top-level BCM driver

mod bcm2xxx_gpio;
mod bcm2xxx_pl011_uart;

pub use bcm2xxx_gpio::*;
pub use bcm2xxx_pl011_uart::*;