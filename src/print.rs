// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Synchronous boot and panic records. Keep the wire format shared by both
//! boards and the serial boot harness (seconds and six microsecond digits).

use core::fmt;

#[doc(hidden)]
pub fn _print(args: fmt::Arguments<'_>) {
  // A failing Display must not trigger a second panic while reporting one.
  let _ = crate::console::console().write_fmt(args);
}

#[doc(hidden)]
pub fn record(args: fmt::Arguments<'_>) {
  let now = crate::time::time_manager().uptime();
  _print(format_args!("[  {:>3}.{:06}] {}\n", now.as_secs(), now.subsec_micros(), args));
}

/// Write a diagnostic without a line terminator.
#[macro_export]
macro_rules! print {
  ($($args:tt)*) => { $crate::print::_print(format_args!($($args)*)) };
}

/// Write a diagnostic line without a timestamp.
#[macro_export]
macro_rules! println {
  () => { $crate::print!("\n") };
  ($($args:tt)+) => { $crate::print!("{}\n", format_args!($($args)+)) };
}

/// Write a timestamped boot record.
#[macro_export]
macro_rules! info {
  ($($args:tt)+) => { $crate::print::record(format_args!($($args)+)) };
}

/// Warnings share the same serial framing as informational records.
#[macro_export]
macro_rules! warn {
  ($($args:tt)+) => { $crate::info!($($args)+) };
}
