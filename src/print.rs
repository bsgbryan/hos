// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Printing functions

use crate::console;
use core::fmt;

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
  console::console().write_fmt(args).unwrap();
}

/// Print without a newline
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {
        $crate::print::_print(format_args!($($arg)*));
    };
}

/// Print with a newline
#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ({
      $crate::print::_print(format_args!("{}\n", format_args!($($arg)*)));
    })
}

/// Prints an info message; with a newline
#[macro_export]
macro_rules! info {
    ($string:expr) => {
        let timestamp = $crate::time::time_manager().uptime();

        $crate::print::_print(format_args!(
          concat!("[  {:>3}.{:06}] ", $string, "\n"),
          timestamp.as_secs(),
          timestamp.subsec_micros(),
        ))
    };
    ($format_string:expr, $($arg:tt)*) => ({
        let timestamp = $crate::time::time_manager().uptime();

        $crate::print::_print(format_args!(
          concat!("[  {:>3}.{:06}] ", $format_string, "\n"),
          timestamp.as_secs(),
          timestamp.subsec_micros(),
          $($arg)*
        ))
    })
}

/// Prints a warning message; with a newline
#[macro_export]
macro_rules! warn {
    ($string:expr) => {
        let timestamp = $crate::time::time_manager().uptime();

        $crate::print::_print(format_args!(
          concat!("[  {:>3}.{:06}] ", $string, "\n"),
          timestamp.as_secs(),
          timestamp.subsec_micros(),
        ))
    };
    ($format_string:expr, $($arg:tt)*) => ({
        let timestamp = $crate::time::time_manager().uptime();

        $crate::print::_print(format_args!(
          concat!("[  {:>3}.{:06}] ", $format_string, "\n"),
          timestamp.as_secs(),
          timestamp.subsec_micros(),
          $($arg)*
        ))
    })
}
