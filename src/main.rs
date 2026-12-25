// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//!
//! HOS' kernel
//! 

#![allow(clippy::upper_case_acronyms)]
#![allow(internal_features)]
#![feature(core_intrinsics)]
#![no_main]
#![no_std]

pub mod block;
mod bsp;
pub mod channel;
mod common;
mod console;
mod cpu;
#[cfg(any(feature = "graphics", feature = "explorer"))]
mod display;
#[cfg(feature = "explorer")]
#[path = "../apps/explorer/src/explorer.rs"]
mod explorer;
#[cfg(feature = "explorer")]
#[path = "../apps/explorer/src/library.rs"]
mod library;
#[cfg(feature = "explorer")]
#[path = "../apps/explorer/src/reader.rs"]
mod reader;
mod driver;
pub mod ecs;
mod exception;
pub mod fs;
#[cfg(any(feature = "graphics", feature = "explorer"))]
mod raster;
#[cfg(all(feature = "graphics", not(feature = "adventure")))]
mod graphics;
#[cfg(feature = "adventure")]
#[path = "../apps/adventure/src/adventure.rs"]
mod adventure;
#[cfg(feature = "adventure")]
#[path = "../apps/adventure/src/scene.rs"]
mod scene;
mod interrupt;
pub mod io;
pub mod memory;
mod panic_wait;
mod print;
mod runtime;
pub mod sim;
pub mod smp;
mod synchronization;
pub mod time;

/// Entered once on the boot core at EL1 with asynchronous exceptions masked.
extern "C" fn kernel_init(firmware: usize) -> ! {
  use interrupt::LocalIrq;
  use memory::mmu::interface::MMU;

  exception::handling_init();
  let start = time::time_manager().uptime();

  let mut trace = memory::Trace::default();
  // SAFETY: x0 is the trusted firmware handoff, consumed before page zero disappears.
  let frames = unsafe { memory::discover(firmware, &mut trace) };
  let source = frames.source;
  let layout = bsp::memory::mmu::virt_mem_layout();
  // Pre-translation panics cannot print. On failure boot without the aperture
  // just far enough to report the specific mailbox error on the UART.
  #[cfg(any(feature = "graphics", feature = "explorer"))]
  let (layout, framebuffer) = {
    let mut layout = layout;
    // SAFETY: sole mailbox owner, before translation and worker release.
    let result = unsafe { display::negotiate(&mut layout, &frames) };
    (layout, result)
  };

  // The boot core has exclusive access until the tables and drivers are published.
  unsafe {
    memory::mmu::mmu().enable_mmu_and_caching(&frames, &layout).expect("MMU initialization failed");
    bsp::driver::init().expect("BSP initialization failed");
  }
  memory::install(frames);
  driver::driver_manager().init_drivers();
  #[cfg(any(feature = "graphics", feature = "explorer"))]
  framebuffer.and_then(display::activate).expect("Framebuffer initialization failed");

  let (level, name) = exception::current_privilege_level();
  assert!(level == exception::PrivilegeLevel::Kernel, "Expected EL1");
  bsp::memory::verify_boot_layout().expect("Invalid boot layout");
  let uart = console::console();
  uart.clear_rx();
  bsp::driver::enable_irqs();
  let online = smp::start();
  exception::asynchronous::Local.unmask();
  let elapsed = time::time_manager().uptime() - start;

  info!("hos v{}", env!("CARGO_PKG_VERSION"));
  info!("Booting on: {}", bsp::board_name());
  info!("Kernel init: {} ns", elapsed.as_nanos());
  info!("Current privilege level: {}", name);
  info!("MMU, caches and boot stack verified");
  if online == smp::ALL_ONLINE {
    info!("SMP: online mask {:#x}, worker stacks verified", online);
  } else {
    warn!("SMP: startup timed out, online mask {:#x}", online);
  }
  #[cfg(feature = "handoff")]
  memory::report(firmware, trace);
  let stats = memory::frame_stats();
  info!("Memory: {} | {} free, {} reserved (64 KiB frames) | guard verified", source, stats.free, stats.reserved);
  layout.print_layout();
  exception::asynchronous::print_state();
  info!("Architectural timer resolution: {} ns", time::time_manager().resolution().as_nanos());
  driver::driver_manager().enumerate();

  #[cfg(feature = "smp_test")]
  smp::test_workers();

  #[cfg(feature = "memory_test")]
  memory::test_memory(firmware);

  #[cfg(feature = "frame_trial")]
  memory::test_frame(firmware, trace.stage);

  #[cfg(feature = "exception_test")]
  exception::test_faults();

  #[cfg(feature = "timer_test")]
  time::test_timers();

  runtime::run(uart)
}
