// SPDX-License-Identifier: MIT OR Apache-2.0
//! rustc --edition=2024 --test -Dwarnings --cfg 'feature="bsp_rpi3"' tests/register_io.rs
//! Repeat for bsp_rpi4. Real drivers and volatile accesses; no simulated CPU or FIFO.

#[path = "../src/bsp/device_driver/common.rs"]
mod raw;
#[path = "../src/bsp/device_driver"]
pub mod device_driver {
  pub mod bcm;
  pub mod uart_rx;
  pub mod uart_tx;
  pub use crate::trace as common;
}
mod bsp { pub(crate) use crate::device_driver; }

#[derive(Debug, PartialEq)]
enum Event {
  Read(usize),
  Write(usize, u32),
  #[cfg(feature = "bsp_rpi3")]
  Delay(u64),
}
use Event::*;

// Observe transfers without replacing the production address calculation or I/O.
pub mod trace {
  use super::*;
  thread_local! {
    static LOG: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(Vec::new()) };
  }
  pub(super) fn record(event: Event) { LOG.with_borrow_mut(|log| log.push(event)); }
  pub(super) fn take() -> Vec<Event> { LOG.take() }

  pub(crate) struct Mmio<const N: usize>(raw::Mmio<N>);
  impl<const N: usize> Mmio<N> {
    pub(crate) const unsafe fn new(base: usize) -> Self { Self(unsafe { raw::Mmio::new(base) }) }
    pub(crate) fn read<const O: usize>(&self) -> u32 {
      record(Read(O));
      self.0.read::<O>()
    }
    pub(crate) fn write<const O: usize>(&self, value: u32) {
      record(Write(O, value));
      self.0.write::<O>(value);
    }
  }
}

// Single-threaded per fixture. Only the interfaces needed by these drivers.
mod synchronization {
  pub struct BootLock<T>(std::cell::RefCell<T>);
  impl<T> BootLock<T> {
    pub const fn new(value: T) -> Self { Self(std::cell::RefCell::new(value)) }
  }
  pub mod interface {
    pub trait Mutex<T> { fn lock<R>(&self, f: impl FnOnce(&mut T) -> R) -> R; }
  }
  impl<T> interface::Mutex<T> for BootLock<T> {
    fn lock<R>(&self, f: impl FnOnce(&mut T) -> R) -> R { f(&mut self.0.borrow_mut()) }
  }
}
mod driver { pub mod interface {
  pub trait DeviceDriver {
    fn compatible(&self) -> &'static str;
    unsafe fn init(&self) -> Result<(), &'static str> { Ok(()) }
  }
} }
mod console { pub mod interface {
  pub trait Write {
    fn try_write_char(&self, c: char) -> bool;
    fn write_fmt(&self, args: core::fmt::Arguments) -> core::fmt::Result;
  }
  pub trait Read { fn try_read_char(&self) -> Option<char>; fn clear_rx(&self); }
  pub trait Statistics {}
  pub trait All: Write + Read + Statistics {}
} }
mod interrupt { pub trait LocalIrq { fn with_masked<R>(&self, f: impl FnOnce() -> R) -> R; } }
mod exception { pub mod asynchronous {
  pub struct Local;
  impl crate::interrupt::LocalIrq for Local {
    fn with_masked<R>(&self, f: impl FnOnce() -> R) -> R { f() }
  }
} }
mod cpu { pub fn nop() { panic!("unexpected blocking UART poll"); } }
#[cfg(feature = "bsp_rpi3")]
mod time {
  pub struct Clock;
  pub fn time_manager() -> Clock { Clock }
  impl Clock {
    pub fn spin_for(&self, delay: core::time::Duration) {
      crate::trace::record(crate::Delay(delay.as_nanos() as u64));
    }
  }
}

use device_driver::bcm::{GPIO, PL011Uart};
use driver::interface::DeviceDriver;
use console::interface::Read as _;

#[test]
fn word_access_at_both_edges_preserves_canaries() {
  let mut words = [0xdead_beef; 5];
  let io = unsafe { raw::Mmio::<12>::new(words[1..].as_mut_ptr() as usize) };
  io.write::<0>(1);
  io.write::<8>(u32::MAX);
  assert_eq!((io.read::<0>(), io.read::<8>()), (1, u32::MAX));
  assert_eq!(words, [0xdead_beef, 1, 0xdead_beef, u32::MAX, 0xdead_beef]);
  assert_eq!(size_of::<raw::Mmio<12>>(), size_of::<usize>());
}

#[test]
#[should_panic(expected = "unaligned MMIO base")]
fn reject_unaligned_base_before_access() {
  unsafe { raw::Mmio::<4>::new(1); }
}

#[test]
#[should_panic(expected = "invalid MMIO window")]
fn reject_wrapping_window_before_access() {
  unsafe { raw::Mmio::<8>::new(usize::MAX - 3); }
}

#[test]
fn gpio_alt0_and_board_specific_pull_sequence() {
  for old in [0, u32::MAX, 0xa5a5_a5a5] {
    let mut words = [u32::MAX; 0xe8 / 4];
    words[1] = old;
    let gpio = unsafe { GPIO::new(words.as_mut_ptr() as usize) };
    assert_eq!(gpio.compatible(), "BCM GPIO");
    gpio.map_pl011_uart();
    let selected = (old & !0x3f000) | 0x24000;
    assert_eq!(words[1], selected);
    let mut expected = vec![Read(4), Write(4, selected)];
    #[cfg(feature = "bsp_rpi3")]
    expected.extend([Write(0x94, 0), Delay(1000), Write(0x98, 0xc000), Delay(1000),
                     Write(0x94, 0), Write(0x98, 0)]);
    #[cfg(feature = "bsp_rpi4")]
    expected.push(Write(0xe4, 0x5000_0000));
    assert_eq!(trace::take(), expected);
  }
}

// Cell permits device-side updates while the driver retains the window address.
type UartWindow = std::cell::Cell<[u32; 0x48 / 4]>;

#[test]
fn boot_latches_divisors_before_enabling_and_preserves_irq_fields() {
  let window = UartWindow::default();
  let words = std::cell::Cell::as_slice_of_cells(&window);
  words[0x34 / 4].set(0xffff);
  let uart = unsafe { PL011Uart::new(window.as_ptr() as usize) };
  assert_eq!(uart.compatible(), "BCM PL011 UART");
  unsafe { uart.init().unwrap(); }
  assert_eq!(trace::take(), [Write(0x38, 0), Read(0x18), Write(0x30, 0), Write(0x44, 0x7ff),
    Write(0x24, 3), Write(0x28, 16), Write(0x2c, 0x70), Write(0x30, 0x301)]);
  words[0x38 / 4].set(0x220);
  uart.enable_rx_irq();
  assert_eq!(words[0x34 / 4].get(), 0xffc2);
  assert_eq!(words[0x38 / 4].get(), 0x270);
  uart.disarm_tx();
  assert_eq!(words[0x38 / 4].get(), 0x250);
  let console: &dyn console::interface::All = &uart;
  console.write_fmt(format_args!("OK")).unwrap();
  assert_eq!(words[0].get(), b'K' as u32);
}

#[test]
fn transaction_budget_for_backpressure_transmit_and_empty_irq() {
  let window = UartWindow::default();
  let words = std::cell::Cell::as_slice_of_cells(&window);
  words[16].set(0x40);
  words[6].set(0x20);
  let uart = unsafe { PL011Uart::new(window.as_ptr() as usize) };
  assert!(!uart.try_tx(0xff));
  assert_eq!(trace::take(), [Read(0x18)]);
  words[6].set(0x10);
  assert!(uart.try_tx(0xff));
  assert_eq!(trace::take(), [Read(0x18), Write(0, 0xff)]);
  assert_eq!(uart.handle_irq(), (false, false));
  assert_eq!(trace::take(), [Read(0x40), Write(0x44, 0x40), Read(0x18)]);
  uart.clear_rx();
  assert_eq!(trace::take(), [Read(0x18)]);
}

#[test]
fn saturated_rx_and_tx_rearm_recover_without_losing_masks() {
  let window = UartWindow::default();
  let words = std::cell::Cell::as_slice_of_cells(&window);
  let uart = unsafe { PL011Uart::new(window.as_ptr() as usize) };
  words[14].set(0x250);
  for cycle in 0..1024 {
    words[6].set(0x20); // TX full, RX continuously nonempty: DR repeats for a whole batch.
    assert!(uart.arm_tx());
    assert_eq!(words[14].get(), 0x270);
    words[16].set(0x30);
    for batch in 0..9 {
      words[0].set(0xf00 | (cycle + batch) % 256);
      assert_eq!(uart.handle_irq(), (true, batch == 0));
      assert_eq!(words[17].get(), 0x20);
      assert_eq!(words[14].get(), 0x250);
      words[16].set(0x10);
      assert_eq!(trace::take().iter().filter(|e| **e == Read(0)).count(), 32);
    }
    // Eight batches fit. The ninth must not overwrite any queued data.
    for i in 0..256 {
      let byte = (cycle + i / 32) as u8;
      assert_eq!(uart.try_read_char(), Some(if byte == 13 { '\n' } else { byte as char }));
    }
    assert_eq!(uart.try_read_char(), None);
    words[6].set(0x10);
    assert!(uart.try_tx(cycle as u8));
    assert_eq!(words[0].get(), cycle % 256);
  }
}
