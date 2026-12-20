// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! One immutable BSP endpoint. Panic output must not borrow a registry lock,
//! allocate, or depend on the dispatcher or on interrupts being enabled.

use core::{fmt, sync::atomic::{AtomicBool, Ordering}};

pub mod interface {
  pub trait All: Sync {
    fn try_read_char(&self) -> Option<char>;
    fn clear_rx(&self);
    fn try_write_char(&self, c: char) -> bool;

    /// Synchronous diagnostics only. Runtime output uses the BSP transmitter.
    fn write_fmt(&self, args: core::fmt::Arguments<'_>) -> core::fmt::Result {
      core::fmt::write(&mut super::Diagnostic(self), args)
    }
  }
}

struct Diagnostic<'a, T: ?Sized>(&'a T);

impl<T: interface::All + ?Sized> fmt::Write for Diagnostic<'_, T> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    for c in text.chars() {
      while !self.0.try_write_char(c) { crate::cpu::nop(); }
    }
    Ok(())
  }
}

pub(crate) struct Route {
  endpoint: &'static dyn interface::All,
  ready: AtomicBool,
}

impl Route {
  pub(crate) const fn new(endpoint: &'static dyn interface::All) -> Self {
    Self { endpoint, ready: AtomicBool::new(false) }
  }

  pub(crate) fn publish(&self) -> Result<(), &'static str> {
    self.ready.compare_exchange(false, true, Ordering::Release, Ordering::Relaxed)
      .map(|_| ()).map_err(|_| "console already published")
  }

  fn current(&self) -> &'static dyn interface::All {
    if self.ready.load(Ordering::Acquire) { self.endpoint } else { &Offline }
  }
}

pub fn console() -> &'static dyn interface::All { crate::bsp::driver::CONSOLE.current() }

// Copyright (c) 2022-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

// Before pin routing, discard even the format arguments: a Display
// implementation could itself depend on a service that is not live yet.

struct Offline;

impl interface::All for Offline {
  fn try_read_char(&self) -> Option<char> { None }
  fn clear_rx(&self) {}
  fn try_write_char(&self, _: char) -> bool { true }
  fn write_fmt(&self, _: core::fmt::Arguments<'_>) -> core::fmt::Result { Ok(()) }
}
