// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! System console

mod null_console;

use crate::synchronization::{
  BootLock,
  self,
};

pub mod interface {
  use core::fmt;

  /// Console write functions
  pub trait Write {
    /// Return false without consuming the character if the transmitter is full.
    fn try_write_char(&self, c: char) -> bool;

    /// Write a Rust format string
    fn write_fmt(&self, args: fmt::Arguments) -> fmt::Result;

    // Block until the last buffered character has been physically put on the TX wire
    // fn flush(&self);
  }

  /// Console read functions
  pub trait Read {
    /// Consume one queued character without waiting for input.
    fn try_read_char(&self) -> Option<char> { None }

    /// Clear the RX buffer
    fn clear_rx(&self);
  }

  /// Super-fun console statistics!
  pub trait Statistics {
    // The number of characters written
    // fn chars_written(&self) -> usize { 0 }

    // Why is this here if it isn't used?
    // This caused hours of frustration because rustc was throwing dead code warning - which this project treats like errors
    // The number of character read
    // fn chars_read(&self) -> usize { 0 }
  }

  pub trait All: Write + Read + Statistics {}
}

static CUR_CONSOLE: BootLock<&'static (dyn interface::All + Sync)> = BootLock::new(&null_console::NULL_CONSOLE);

use synchronization::interface::Mutex;

/// Register the console
pub fn register_console(new_console: &'static (dyn interface::All + Sync)) {
  CUR_CONSOLE.lock(|c| *c = new_console);
}

pub fn console() -> &'static dyn interface::All {
  CUR_CONSOLE.lock(|c| *c)
}